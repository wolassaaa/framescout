//! Tauri shell: thin commands over `framescout_core::Library`, plus a
//! background job that fills the thumbnail and preview cache and measures
//! each photo for the quick sharpness pass, a watcher that
//! notices memory cards, and the card import job.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use framescout_core::analyze::subject::{model_name, model_path};
use framescout_core::analyze::Score;
#[cfg(feature = "detector")]
use framescout_core::analyze::Subject;
use framescout_core::ingest;
use framescout_core::library::eager_previews;
use framescout_core::{
    Card, CopyPlan, CopyProgress, CopyReport, DerivedKind, Destination, ExportPlan, ExportReport,
    FinishOptions, FinishPlan, FinishReport, FinishSummary, Held, HoldingFolder, Library,
    MarkUpdate, Photo, RecycleBin, Shoot, SystemBin, UndoReport,
};
use rayon::prelude::*;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

struct AppState {
    library: Arc<Library>,
    /// Bumped whenever a shoot is opened; older cache jobs stop early.
    job_generation: Arc<AtomicU64>,
    pool: Arc<rayon::ThreadPool>,
    data_dir: PathBuf,
    /// Set while a card import runs: the card's label, and the flag that stops it.
    import: Mutex<Option<(String, Arc<AtomicBool>)>>,
    /// Set while a finishing run or its undo moves files. Only one of those
    /// runs at a time, and never during a card import: each of them changes
    /// which files a shoot has.
    moving: Arc<AtomicBool>,
    /// Set to stop the export that is running after the photo it is at.
    export_stop: Arc<AtomicBool>,
    /// The subject detector's model file, when the app was built with the
    /// detector and a model is on this machine. `None`: no subject analysis.
    subject_model: Option<PathBuf>,
    /// The detector, loaded by the first job that needs it.
    #[cfg(feature = "detector")]
    finder: Arc<Mutex<Option<Arc<framescout_core::analyze::subject::Finder>>>>,
    /// The CLIP judge, loaded with the detector; the inner `None` when its
    /// files are not on this machine or it would not load.
    #[cfg(feature = "detector")]
    judge: Judge,
    /// Where the CLIP judge's files are, when they are on this machine.
    #[cfg(feature = "detector")]
    judge_folder: Option<PathBuf>,
    /// The shoots a detector job is looking at: one job per shoot at a time.
    #[cfg(feature = "detector")]
    detecting: Busy,
}

/// The CLIP judge once it has been loaded: `None` before (and always when
/// its files are not on this machine), `Some(Err)` with why it would not load.
#[cfg(feature = "detector")]
type Judge = Arc<Mutex<Option<Result<Arc<framescout_core::analyze::clip::Clip>, String>>>>;

/// The folders a model may be under: the app's data folder, then the
/// folders above the working directory (the repository's `models` folder
/// when run from source).
fn model_roots(data_dir: &Path) -> Vec<PathBuf> {
    let mut roots = vec![data_dir.to_path_buf()];
    if let Ok(here) = std::env::current_dir() {
        roots.extend(here.ancestors().map(Path::to_path_buf));
    }
    roots
}

/// Where the detector's model is: the file `FRAMESCOUT_MODEL` names, else
/// `models\owlv2\model.onnx` or `models\yolox_s.onnx` in the app's data
/// folder or in a folder above the working directory (the repository's
/// `models` folder when run from source).
fn find_subject_model(data_dir: &Path) -> Option<PathBuf> {
    if !cfg!(feature = "detector") {
        return None;
    }
    let named = std::env::var_os("FRAMESCOUT_MODEL").map(PathBuf::from);
    model_path(named.as_deref(), &model_roots(data_dir))
}

/// Holds [`AppState::moving`] until dropped.
struct Moving(Arc<AtomicBool>);

impl Drop for Moving {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// The error when files are already being moved or copied.
const BUSY: &str = "shoot-busy";

/// Claims the right to move files, or says that something else is at it.
fn begin_moving(state: &AppState) -> CommandResult<Moving> {
    // Held across both checks, so a card import cannot start in between.
    let import = state.import.lock().unwrap_or_else(|p| p.into_inner());
    if import.is_some() || state.moving.swap(true, Ordering::SeqCst) {
        return Err(BUSY.into());
    }
    Ok(Moving(state.moving.clone()))
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportProgress {
    /// The card's label, so a window reloaded during the copy can show it again.
    label: String,
    progress: CopyProgress,
    /// The shoot the photos go into, once the first one has landed.
    shoot_id: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportDone {
    report: Option<CopyReport>,
    shoot_id: Option<String>,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenedShoot {
    shoot: Shoot,
    photos: Vec<Photo>,
    /// The detector that scores this shoot's photos ("OWLv2", "YOLOX");
    /// `None` when there is none, and bursts are ordered by sharpness alone.
    subject_model: Option<&'static str>,
}

#[cfg(feature = "detector")]
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SubjectEvent {
    photo_id: String,
    subject: Subject,
}

#[cfg(feature = "detector")]
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SubjectProgress {
    shoot_id: String,
    /// Photos looked at in this run, and how many it set out to look at.
    done: usize,
    total: usize,
    /// Why the detector could not be started, when it could not.
    error: Option<String>,
    /// Why the CLIP judge would not load, when its files are on this
    /// machine and it would not. Cars are then judged by the pixel measures
    /// alone, which a fence fools, until the app is started again and it loads.
    judge_error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DerivedEvent {
    photo_id: String,
    kind: &'static str,
    path: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScoredEvent {
    photo_id: String,
    score: Score,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct CacheProgress {
    shoot_id: String,
    done: usize,
    total: usize,
}

type CommandResult<T> = Result<T, String>;

fn to_message(error: anyhow::Error) -> String {
    format!("{error:#}")
}

// Every command that reads the library or a disk is `async` and does its
// work on a blocking thread: a command that is not `async` runs on the
// window's own thread, and the window stops answering while it waits.

#[tauri::command]
async fn list_shoots(app: AppHandle, state: State<'_, AppState>) -> CommandResult<Vec<Shoot>> {
    let library = state.library.clone();
    let shoots = blocking(move || library.shoots()).await?;
    // The covers are in each drive's cache.
    for shoot in &shoots {
        allow_cache(&app, &state, shoot);
    }
    Ok(shoots)
}

#[tauri::command]
async fn import_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> CommandResult<OpenedShoot> {
    // An import drops the records of photos no longer in the folder. While
    // a finishing run or its undo moves files, or a card is copied, the
    // folder is not what it will be, so the import waits for them.
    let moving = begin_moving(&state)?;
    let library = state.library.clone();
    let shoot = tauri::async_runtime::spawn_blocking(move || {
        let _moving = moving;
        library.import_folder(&PathBuf::from(path))
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(to_message)?;
    let library = state.library.clone();
    let model = state.subject_model.as_deref().map(model_name);
    let opened = blocking(move || {
        let photos = library.photos(&shoot.id)?;
        Ok(OpenedShoot {
            shoot,
            photos,
            subject_model: model,
        })
    })
    .await?;
    allow_reading(&app, &state, &opened.shoot);
    start_cache_job(app, &state, &opened.shoot.id, &opened.photos);
    Ok(opened)
}

/// Lets the interface read the photos of a shoot's folder, so the loupe can
/// show the camera's own JPEG one pixel to one. The asset protocol only
/// serves files; nothing in the folder can be changed through it.
fn allow_reading(app: &AppHandle, state: &AppState, shoot: &Shoot) {
    let _ = app
        .asset_protocol_scope()
        .allow_directory(Path::new(&shoot.root), true);
    allow_cache(app, state, shoot);
}

/// Lets the interface read the thumbnails and previews of a shoot's photos,
/// in the cache of the drive they are on.
fn allow_cache(app: &AppHandle, state: &AppState, shoot: &Shoot) {
    let cache = state.library.cache_dir_for(Path::new(&shoot.root));
    let _ = app.asset_protocol_scope().allow_directory(&cache, true);
}

/// A shoot and its photos as they are now. `model` is the detector's model
/// file, when there is one.
fn load_shoot(
    library: &Library,
    shoot_id: &str,
    model: Option<&Path>,
) -> anyhow::Result<OpenedShoot> {
    let shoot = library
        .shoot(shoot_id)?
        .ok_or_else(|| anyhow::anyhow!("unknown shoot {shoot_id}"))?;
    let photos = library.photos(&shoot.id)?;
    Ok(OpenedShoot {
        shoot,
        photos,
        subject_model: model.map(model_name),
    })
}

#[tauri::command]
async fn open_shoot(
    app: AppHandle,
    state: State<'_, AppState>,
    shoot_id: String,
) -> CommandResult<OpenedShoot> {
    let library = state.library.clone();
    let model = state.subject_model.clone();
    let opened = blocking(move || load_shoot(&library, &shoot_id, model.as_deref())).await?;
    allow_reading(&app, &state, &opened.shoot);
    start_cache_job(app, &state, &opened.shoot.id, &opened.photos);
    Ok(opened)
}

/// Generates (or finds) the review preview for one photo. The UI calls this
/// for the current photo and a few ahead of it, so it never waits on the
/// background job's order.
#[tauri::command]
async fn ensure_preview(state: State<'_, AppState>, photo_id: String) -> CommandResult<String> {
    let library = state.library.clone();
    tauri::async_runtime::spawn_blocking(move || {
        library.ensure_derived(&photo_id, DerivedKind::Preview)
    })
    .await
    .map_err(|error| error.to_string())?
    .map(|path| path.to_string_lossy().into_owned())
    .map_err(to_message)
}

/// Stores keep/reject, stars and colour for a batch of photos at once.
#[tauri::command]
async fn apply_marks(state: State<'_, AppState>, updates: Vec<MarkUpdate>) -> CommandResult<()> {
    let library = state.library.clone();
    blocking(move || library.apply_marks(&updates)).await
}

/// Runs library work that touches many files off the interface thread.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> CommandResult<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
        .map_err(to_message)
}

/// The folder a shoot was imported from.
fn shoot_root(library: &Library, shoot_id: &str) -> anyhow::Result<PathBuf> {
    let shoot = library
        .shoot(shoot_id)?
        .ok_or_else(|| anyhow::anyhow!("unknown shoot {shoot_id}"))?;
    Ok(PathBuf::from(shoot.root))
}

/// The place rejects are moved to: the holding folder `确定删除` on the
/// photos' own drive, or the Windows Recycle Bin.
fn bin_for(destination: Destination) -> Box<dyn RecycleBin> {
    match destination {
        Destination::Holding => Box::new(HoldingFolder::system()),
        Destination::RecycleBin => Box::new(SystemBin),
    }
}

/// What finishing the shoot would do with its rejects going to
/// `destination`. Changes nothing.
#[tauri::command]
async fn finish_plan(
    state: State<'_, AppState>,
    shoot_id: String,
    destination: Destination,
) -> CommandResult<FinishPlan> {
    let library = state.library.clone();
    blocking(move || library.finish_plan(&shoot_id, bin_for(destination).as_ref())).await
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FinishProgress {
    shoot_id: String,
    /// Photos moved so far, and how many are to move.
    done: u32,
    total: u32,
}

/// Moves rejects to the holding folder or the Recycle Bin and writes
/// sidecars, as the options say. The interface calls this only after the
/// user has confirmed the plan, and passes that plan's `token`: if the shoot
/// has changed since, nothing is done (`plan-changed`). Refused while other
/// files are moving (`shoot-busy`). Emits `finish-progress` as photos move.
#[tauri::command]
async fn finish_shoot(
    app: AppHandle,
    state: State<'_, AppState>,
    shoot_id: String,
    options: FinishOptions,
    token: String,
) -> CommandResult<FinishReport> {
    let moving = begin_moving(&state)?;
    // Stop filling the cache for photos that are about to leave.
    state.job_generation.fetch_add(1, Ordering::SeqCst);
    let library = state.library.clone();
    let events = app.clone();
    let id = shoot_id.clone();
    let report = blocking(move || {
        let _moving = moving;
        let progress = |done, total| {
            let _ = app.emit(
                "finish-progress",
                FinishProgress {
                    shoot_id: shoot_id.clone(),
                    done,
                    total,
                },
            );
        };
        library.finish_confirmed(
            &shoot_id,
            &options,
            &token,
            bin_for(options.destination).as_ref(),
            &progress,
        )
    })
    .await;
    if report.is_err() {
        // Nothing or not everything moved, and the shoot stays open: the
        // previews and scores stopped above carry on. After a run that
        // went through, the interface opens the shoot again, which does it.
        let library = state.library.clone();
        let of = id.clone();
        if let Ok(photos) = blocking(move || library.photos(&of)).await {
            start_cache_job(events, &state, &id, &photos);
        }
    }
    report
}

/// The folder a shoot's rejects are held in (`确定删除` at the root of its
/// drive) and how much is in it. `None` when the shoot is on a drive files
/// are never moved on. Reads only.
#[tauri::command]
async fn holding_folder(
    state: State<'_, AppState>,
    shoot_id: String,
) -> CommandResult<Option<Held>> {
    let library = state.library.clone();
    blocking(move || Ok(HoldingFolder::system().held(&shoot_root(&library, &shoot_id)?))).await
}

/// Shows a shoot's holding folder in Explorer. The folder is worked out
/// here from the shoot, so nothing else can be opened through this command.
#[tauri::command]
async fn open_holding_folder(state: State<'_, AppState>, shoot_id: String) -> CommandResult<()> {
    let library = state.library.clone();
    blocking(move || {
        let held = HoldingFolder::system()
            .held(&shoot_root(&library, &shoot_id)?)
            .filter(|held| held.exists)
            .ok_or_else(|| anyhow::anyhow!("holding-folder-missing"))?;
        std::process::Command::new("explorer.exe")
            .arg(&held.path)
            .spawn()?;
        Ok(())
    })
    .await
}

/// The latest finishing run of the shoot that can still be taken back.
#[tauri::command]
async fn last_finish(
    state: State<'_, AppState>,
    shoot_id: String,
) -> CommandResult<Option<FinishSummary>> {
    let library = state.library.clone();
    blocking(move || library.last_finish(&shoot_id)).await
}

/// Takes a finishing run back: files return from where the run moved them
/// (the holding folder or the Recycle Bin), sidecars return to what they were.
#[tauri::command]
async fn undo_finish(state: State<'_, AppState>, batch_id: String) -> CommandResult<UndoReport> {
    let moving = begin_moving(&state)?;
    let library = state.library.clone();
    blocking(move || {
        let _moving = moving;
        let destination = library.finish_destination(&batch_id)?;
        library.undo_finish(&batch_id, bin_for(destination).as_ref())
    })
    .await
}

/// The memory cards plugged in now.
#[tauri::command]
async fn list_cards() -> CommandResult<Vec<Card>> {
    blocking(|| Ok(plugged_cards())).await
}

fn plugged_cards() -> Vec<Card> {
    ingest::card_roots()
        .into_iter()
        .filter_map(|(root, label)| ingest::card_at(&root, &label))
        .collect()
}

/// The card a chosen folder belongs to, for readers Windows does not report
/// as removable and for copies of a card on disk.
#[tauri::command]
async fn card_from_folder(path: String) -> CommandResult<Card> {
    blocking(move || {
        let root = ingest::card_root(Path::new(&path)).ok_or_else(|| anyhow::anyhow!("no-dcim"))?;
        let label = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.to_string_lossy().trim_end_matches('\\').to_string());
        ingest::card_at(&root, &label).ok_or_else(|| anyhow::anyhow!("no-dcim"))
    })
    .await
}

/// What importing the card would do. Writes nothing.
#[tauri::command]
async fn plan_card_import(
    card_root: String,
    photo_root: String,
    date: String,
    name: String,
) -> CommandResult<CopyPlan> {
    blocking(move || {
        let dest = ingest::shoot_folder(Path::new(&photo_root), &date, &name)?;
        ingest::plan_copy(Path::new(&card_root), &dest)
    })
    .await
}

/// How often photos that have landed are added to the shoot during a copy.
const IMPORT_FLUSH: Duration = Duration::from_millis(1000);

/// Copies the card into `dest` in the background. Progress arrives as
/// `import-progress` events, the end as one `import-done` event.
#[tauri::command]
fn start_card_import(
    app: AppHandle,
    state: State<'_, AppState>,
    card_root: String,
    label: String,
    dest: String,
) -> CommandResult<()> {
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut running = state.import.lock().unwrap_or_else(|p| p.into_inner());
        if running.is_some() {
            return Err("import-running".into());
        }
        if state.moving.load(Ordering::SeqCst) {
            return Err(BUSY.into());
        }
        *running = Some((label.clone(), stop.clone()));
    }
    let library = state.library.clone();
    let pool = state.pool.clone();
    let data_dir = state.data_dir.clone();
    std::thread::spawn(move || {
        let mut shoot_id: Option<String> = None;
        let copying = Arc::new(AtomicBool::new(true));
        // Whatever happens in the copy, the import ends and says so; a
        // panic must not leave the interface waiting and the next import refused.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            copy_card(
                &app,
                &library,
                &pool,
                &data_dir,
                (&card_root, &label),
                &dest,
                (&stop, &copying),
                &mut shoot_id,
            )
        }))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("the copy stopped on an internal error")));
        // The detector following the copy takes one last look, then ends.
        copying.store(false, Ordering::SeqCst);
        let done = match result {
            Ok(report) => ImportDone {
                report: Some(report),
                shoot_id,
                error: None,
            },
            Err(error) => ImportDone {
                report: None,
                shoot_id,
                error: Some(to_message(error)),
            },
        };
        if let Some(state) = app.try_state::<AppState>() {
            *state.import.lock().unwrap_or_else(|p| p.into_inner()) = None;
        }
        let _ = app.emit("import-done", done);
    });
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn copy_card(
    app: &AppHandle,
    library: &Arc<Library>,
    pool: &Arc<rayon::ThreadPool>,
    data_dir: &Path,
    (card_root, label): (&str, &str),
    dest: &str,
    (stop, copying): (&AtomicBool, &Arc<AtomicBool>),
    shoot_id: &mut Option<String>,
) -> anyhow::Result<CopyReport> {
    #[cfg(not(feature = "detector"))]
    let _ = copying;
    #[cfg(feature = "detector")]
    let mut following = false;
    let dest = PathBuf::from(dest);
    let plan = ingest::plan_copy(Path::new(card_root), &dest)?;
    let mut landed = Vec::new();
    let mut last = Instant::now();
    let flush = |landed: &mut Vec<framescout_core::scan::ScannedPhoto>,
                 shoot_id: &mut Option<String>|
     -> anyhow::Result<()> {
        if landed.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = landed
            .iter()
            .map(|photo| Library::photo_id(&photo.jpeg))
            .collect();
        let shoot = library.add_photos(&dest, std::mem::take(landed))?;
        *shoot_id = Some(shoot.id);
        // Thumbnails for the new photos, alongside the copy.
        let (app, library, folder) = (app.clone(), library.clone(), dest.clone());
        pool.spawn(move || {
            let previews = eager_previews(library.cache_free_space(&folder));
            ids.par_iter()
                .for_each(|id| derive_and_announce(&app, &library, id, previews));
        });
        Ok(())
    };
    let mut failure = None;
    let report = ingest::run_copy(&plan, data_dir, |progress, photo| {
        landed.extend(photo);
        if shoot_id.is_none() || last.elapsed() >= IMPORT_FLUSH {
            if let Err(error) = flush(&mut landed, shoot_id) {
                failure = Some(error);
                return false;
            }
            last = Instant::now();
            // The detector looks at the photos as they land, so the shoot is
            // scored about when the card is copied, not after it is opened.
            #[cfg(feature = "detector")]
            if !following {
                if let Some(id) = shoot_id.clone() {
                    following = true;
                    follow_card(app, id, copying.clone());
                }
            }
            let _ = app.emit(
                "import-progress",
                ImportProgress {
                    label: label.to_string(),
                    progress: progress.clone(),
                    shoot_id: shoot_id.clone(),
                },
            );
        }
        !stop.load(Ordering::SeqCst)
    })?;
    if let Some(error) = failure {
        return Err(error);
    }
    flush(&mut landed, shoot_id)?;
    // One full scan settles the shoot: RAW files without a JPEG, and the
    // photos' final pairing.
    if shoot_id.is_some() || report.photos > 0 {
        *shoot_id = Some(library.import_folder(&dest)?.id);
    }
    Ok(report)
}

/// Stops the running card import after the photo being copied.
#[tauri::command]
fn cancel_card_import(state: State<'_, AppState>) {
    if let Some((_, stop)) = state
        .import
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
    {
        stop.store(true, Ordering::SeqCst);
    }
}

/// The label of the card being imported, if an import runs: a window
/// reloaded during the copy shows its progress again from this.
#[tauri::command]
fn card_import_running(state: State<'_, AppState>) -> Option<String> {
    state
        .import
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .map(|(label, _)| label.clone())
}

/// A shoot's photos as they are now, without starting the cache job: used
/// while a card import adds photos to it.
#[tauri::command]
async fn shoot_photos(
    app: AppHandle,
    state: State<'_, AppState>,
    shoot_id: String,
) -> CommandResult<OpenedShoot> {
    let library = state.library.clone();
    let model = state.subject_model.clone();
    let opened = blocking(move || load_shoot(&library, &shoot_id, model.as_deref())).await?;
    allow_reading(&app, &state, &opened.shoot);
    Ok(opened)
}

/// The shoot's cars grouped by what they look like, the largest group
/// first. Empty until the detector has looked at the photos with the CLIP
/// judge.
#[tauri::command]
async fn car_collections(
    state: State<'_, AppState>,
    shoot_id: String,
) -> CommandResult<Vec<framescout_core::analyze::collect::Collection>> {
    let library = state.library.clone();
    blocking(move || library.car_collections(&shoot_id)).await
}

/// Calls the collection `photo_id` is in `name` (an empty name takes it
/// away); collections with one name are one. Returns the shoot's collections.
#[tauri::command]
async fn name_collection(
    state: State<'_, AppState>,
    shoot_id: String,
    photo_id: String,
    name: String,
) -> CommandResult<Vec<framescout_core::analyze::collect::Collection>> {
    let library = state.library.clone();
    blocking(move || library.name_collection(&shoot_id, &photo_id, &name)).await
}

/// What exporting `photo_ids` would copy: how many photos and RAWs, and
/// how large they are. Changes nothing.
#[tauri::command]
async fn export_plan(
    state: State<'_, AppState>,
    photo_ids: Vec<String>,
) -> CommandResult<ExportPlan> {
    let library = state.library.clone();
    blocking(move || {
        Ok(framescout_core::export::plan(
            &library.export_sources(&photo_ids)?,
        ))
    })
    .await
}

/// Copies `photo_ids` (with their RAWs when `with_raw`) into the folder
/// `dest`, which the person chose. The photos are only read and nothing in
/// the folder is overwritten. Emits `export-progress` after each photo.
/// Refused while a finishing run moves files (`shoot-busy`).
#[tauri::command]
async fn export_photos(
    app: AppHandle,
    state: State<'_, AppState>,
    photo_ids: Vec<String>,
    dest: String,
    with_raw: bool,
) -> CommandResult<ExportReport> {
    if state.moving.load(Ordering::SeqCst) {
        return Err(BUSY.into());
    }
    let stop = state.export_stop.clone();
    stop.store(false, Ordering::SeqCst);
    let library = state.library.clone();
    blocking(move || {
        let sources = library.export_sources(&photo_ids)?;
        framescout_core::export::run(&sources, Path::new(&dest), with_raw, &mut |progress| {
            let _ = app.emit("export-progress", progress.clone());
            !stop.load(Ordering::SeqCst)
        })
    })
    .await
}

/// Stops the running export after the photo it is copying.
#[tauri::command]
fn cancel_export(state: State<'_, AppState>) {
    state.export_stop.store(true, Ordering::SeqCst);
}

/// How often the drives are looked at for a memory card.
const CARD_POLL: Duration = Duration::from_secs(2);

/// Announces each memory card when it appears (`card-inserted`) and when it
/// goes (`card-removed`). Windows sends no event to a program without a
/// window procedure of its own, so the drives are looked at every two
/// seconds; that reads only each drive's root folder.
fn watch_cards(app: AppHandle) {
    std::thread::spawn(move || {
        let mut known: HashSet<PathBuf> = ingest::card_roots()
            .into_iter()
            .map(|(root, _)| root)
            .collect();
        loop {
            std::thread::sleep(CARD_POLL);
            let now = ingest::card_roots();
            let roots: HashSet<PathBuf> = now.iter().map(|(root, _)| root.clone()).collect();
            for (root, label) in &now {
                if !known.contains(root) {
                    if let Some(card) = ingest::card_at(root, label) {
                        let _ = app.emit("card-inserted", card);
                    }
                }
            }
            for root in known.difference(&roots) {
                let _ = app.emit("card-removed", root.to_string_lossy().into_owned());
            }
            known = roots;
        }
    });
}

/// Makes a photo's thumbnail and preview and measures it for the quick pass
/// (one read of the source), then tells the window: `derived` for each image
/// and `scored` with the suggestion. A photo that cannot be measured (too
/// small, say) still gets its images.
fn derive_and_announce(app: &AppHandle, library: &Library, id: &str, previews: bool) {
    let (thumb, preview) = match library.prepare_with(id, previews) {
        Ok(prepared) => {
            let _ = app.emit(
                "scored",
                ScoredEvent {
                    photo_id: id.to_string(),
                    score: prepared.score,
                },
            );
            (prepared.thumb, prepared.preview)
        }
        Err(error) => {
            eprintln!("measure {id}: {error:#}");
            let made = if previews {
                library
                    .ensure_all(id)
                    .map(|(thumb, preview)| (thumb, Some(preview)))
            } else {
                library
                    .ensure_derived(id, DerivedKind::Thumb)
                    .map(|thumb| (thumb, None))
            };
            match made {
                Ok(paths) => paths,
                Err(error) => {
                    eprintln!("derive {id}: {error:#}");
                    return;
                }
            }
        }
    };
    let made = [("thumb", Some(thumb)), ("preview", preview)];
    for (kind, path) in made
        .into_iter()
        .filter_map(|(kind, path)| Some((kind, path?)))
    {
        let _ = app.emit(
            "derived",
            DerivedEvent {
                photo_id: id.to_string(),
                kind,
                path: path.to_string_lossy().into_owned(),
            },
        );
    }
}

/// How many photos are processed together. Batches run in capture order, so
/// the first screen of the grid fills first; photos inside a batch run in
/// parallel.
const CACHE_BATCH: usize = 48;

/// Generates thumbnail and preview for every photo, one source read each.
/// The loupe asks for its own previews on demand, so it never waits on this.
/// With the cache's drive short of room (`eager_previews`, checked before
/// each batch) only thumbnails are made ahead.
fn start_cache_job(app: AppHandle, state: &State<'_, AppState>, shoot_id: &str, photos: &[Photo]) {
    let generation = state.job_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let current = state.job_generation.clone();
    let library = state.library.clone();
    let pool = state.pool.clone();
    let shoot_id = shoot_id.to_string();
    let ids: Vec<String> = photos.iter().map(|photo| photo.id.clone()).collect();
    // The detector starts at once, beside the cache job, not after it: the
    // graphics card does one photo at a time and is what both wait on, so
    // running them together had 120 photos fully looked at in 19.5 s
    // instead of 26, while the thumbnails took 12.5 s instead of 10.
    #[cfg(feature = "detector")]
    if let Some(detector) = Detector::from_state(&app, state) {
        let (current, shoot_id) = (state.job_generation.clone(), shoot_id.to_string());
        std::thread::spawn(move || {
            let still_wanted = || current.load(Ordering::SeqCst) == generation;
            detector.look(&shoot_id, &still_wanted, &Mutex::default(), true);
        });
    }

    std::thread::spawn(move || {
        let total = ids.len();
        let done = AtomicUsize::new(0);
        let emit_progress = |done: usize| {
            let _ = app.emit(
                "cache-progress",
                CacheProgress {
                    shoot_id: shoot_id.clone(),
                    done,
                    total,
                },
            );
        };
        emit_progress(0);
        for batch in ids.chunks(CACHE_BATCH) {
            if current.load(Ordering::SeqCst) != generation {
                return;
            }
            let previews =
                eager_previews(batch.first().and_then(|id| library.cache_free_space_of(id)));
            pool.install(|| {
                batch.par_iter().for_each(|id| {
                    derive_and_announce(&app, &library, id, previews);
                    done.fetch_add(1, Ordering::Relaxed);
                });
            });
            emit_progress(done.load(Ordering::Relaxed));
        }
    });
}

/// How many photos the detector's job takes on between progress reports.
#[cfg(feature = "detector")]
const SUBJECT_BATCH: usize = 16;

/// At most this many photos are read for the detector at once. The calls
/// take turns on the graphics card, which is as busy as it gets from about
/// this many (`examples/subject_recheck.rs`); more threads only hold more
/// 4096-pixel decodes in memory, on a machine that may be short of it.
#[cfg(feature = "detector")]
const SUBJECT_THREADS: usize = 4;

/// What a detector job needs from the app, taken out of its state.
#[cfg(feature = "detector")]
#[derive(Clone)]
struct Detector {
    app: AppHandle,
    library: Arc<Library>,
    pool: Arc<rayon::ThreadPool>,
    finder: Arc<Mutex<Option<Arc<framescout_core::analyze::subject::Finder>>>>,
    judge: Judge,
    /// Where the CLIP judge's files are, when they are on this machine.
    judge_folder: Option<PathBuf>,
    model: PathBuf,
    detecting: Busy,
    /// Set while finishing moves files: a job following a copy stops then.
    moving: Arc<AtomicBool>,
}

#[cfg(feature = "detector")]
impl Detector {
    /// None when there is no model on this machine.
    fn from_state(app: &AppHandle, state: &AppState) -> Option<Self> {
        Some(Self {
            app: app.clone(),
            library: state.library.clone(),
            pool: state.pool.clone(),
            finder: state.finder.clone(),
            judge: state.judge.clone(),
            judge_folder: state.judge_folder.clone(),
            model: state.subject_model.clone()?,
            detecting: state.detecting.clone(),
            moving: state.moving.clone(),
        })
    }

    /// Looks at every photo of the shoot the detector has not seen in its
    /// current version, stores what it finds and announces it (`subject`),
    /// and says how many it stored; None when the detector cannot start.
    /// Photos are read and measured in parallel; the detector itself takes
    /// one call at a time. Waits while another job is at this shoot, and
    /// stops between two photos once `still_wanted` says no (another shoot
    /// was opened). A photo that cannot be read goes into `unreadable` and
    /// is not tried again by a job given the same set. With nothing to look
    /// at, says so (clearing an earlier error) only when `announce_idle`.
    /// Reads only.
    fn look(
        &self,
        shoot_id: &str,
        still_wanted: &(dyn Fn() -> bool + Sync),
        unreadable: &Mutex<HashSet<String>>,
        announce_idle: bool,
    ) -> Option<usize> {
        use framescout_core::analyze::subject::{analyse, Finder};

        let Some(_claim) = claim_when_free(&self.detecting, shoot_id, still_wanted) else {
            return Some(0);
        };
        let (app, library) = (&self.app, &self.library);
        let name = model_name(&self.model);
        // Cars the judge has not seen wait for it while it can be had: its
        // files are here and it has not failed to load in this run.
        let judge_expected = self.judge_folder.is_some() && self.judge_failure().is_none();
        let Ok(mut jobs) = library.subjects_pending(shoot_id, name, judge_expected) else {
            return Some(0);
        };
        {
            let unreadable = unreadable.lock().unwrap_or_else(|p| p.into_inner());
            jobs.retain(|job| !unreadable.contains(&job.photo_id));
        }
        if jobs.is_empty() && !announce_idle {
            return Some(0);
        }
        let report = |done: usize, total: usize, error: Option<String>| {
            let _ = app.emit(
                "subject-progress",
                SubjectProgress {
                    shoot_id: shoot_id.to_string(),
                    done,
                    total,
                    error,
                    judge_error: self.judge_failure(),
                },
            );
        };
        report(0, jobs.len(), None);
        if jobs.is_empty() {
            return Some(0);
        }
        // Loading takes a few seconds and happens once for the app's run.
        let finder = {
            let mut slot = self.finder.lock().unwrap_or_else(|p| p.into_inner());
            match slot.as_ref() {
                Some(finder) => finder.clone(),
                None => match Finder::load(&self.model) {
                    Ok(loaded) => slot.insert(Arc::new(loaded)).clone(),
                    Err(error) => {
                        report(0, jobs.len(), Some(to_message(error)));
                        return None;
                    }
                },
            }
        };
        // The judge is optional: without its files, or if it will not load,
        // cars are judged by the pixel measures alone. A load that fails is
        // said in every report, not tried again in this run.
        let judge = self.judge();
        if judge.is_none() && jobs.iter().any(|job| job.rejudge) {
            // Looked at already; without the judge there is nothing to add.
            jobs.retain(|job| !job.rejudge);
            report(0, jobs.len(), None);
            if jobs.is_empty() {
                return Some(0);
            }
        }
        let total = jobs.len();
        // Cars stored before the judge was asked whether they are racing
        // cars: answered from their stored looks, no photo is read.
        if let Some(judge) = judge.as_deref() {
            let _ = library.fill_racing(|look| judge.racing(look));
        }
        let done = AtomicUsize::new(0);
        let stored = AtomicUsize::new(0);
        for batch in jobs.chunks(SUBJECT_BATCH) {
            if !still_wanted() {
                break;
            }
            // One task per share of the batch: never more than SUBJECT_THREADS
            // photos in hand, however many threads the pool has.
            let share = batch.len().div_ceil(SUBJECT_THREADS).max(1);
            self.pool.install(|| {
                batch.par_chunks(share).for_each(|jobs| {
                    for job in jobs {
                        if !still_wanted() {
                            return;
                        }
                        // A photo that cannot be read now stays to be looked at
                        // the next time the shoot is opened.
                        match analyse(&finder, judge.as_deref(), &job.jpeg, job.orientation) {
                            Ok(subject) => {
                                // The judge failed on this photo: it is kept
                                // without the judge's reading, and judged again
                                // when the shoot is next opened, not by this job.
                                if judge.is_some() && !subject.judged {
                                    unreadable
                                        .lock()
                                        .unwrap_or_else(|p| p.into_inner())
                                        .insert(job.photo_id.clone());
                                }
                                if library.store_subject(job, name, &subject).is_ok() {
                                    stored.fetch_add(1, Ordering::Relaxed);
                                    let _ = app.emit(
                                        "subject",
                                        SubjectEvent {
                                            photo_id: job.photo_id.clone(),
                                            subject,
                                        },
                                    );
                                }
                            }
                            Err(_) => {
                                unreadable
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .insert(job.photo_id.clone());
                            }
                        }
                        done.fetch_add(1, Ordering::Relaxed);
                    }
                });
            });
            report(done.load(Ordering::Relaxed), total, None);
        }
        Some(stored.load(Ordering::Relaxed))
    }

    /// The CLIP judge, loaded the first time it is asked for when its files
    /// are on this machine. `None` without them, or when it would not load.
    fn judge(&self) -> Option<Arc<framescout_core::analyze::clip::Clip>> {
        let folder = self.judge_folder.as_deref()?;
        let mut slot = self.judge.lock().unwrap_or_else(|p| p.into_inner());
        slot.get_or_insert_with(|| {
            framescout_core::analyze::clip::Clip::load(folder)
                .map(Arc::new)
                .map_err(to_message)
        })
        .as_ref()
        .ok()
        .cloned()
    }

    /// Why the judge would not load, once it has failed to.
    fn judge_failure(&self) -> Option<String> {
        let slot = self.judge.lock().unwrap_or_else(|p| p.into_inner());
        slot.as_ref()
            .and_then(|loaded| loaded.as_ref().err().cloned())
    }
}

/// Starts the detector on a shoot a card import is filling, if there is a
/// model. It runs beside the copy, which reads the card on its own thread.
#[cfg(feature = "detector")]
fn follow_card(app: &AppHandle, shoot_id: String, copying: Arc<AtomicBool>) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Some(detector) = Detector::from_state(app, &state) else {
        return;
    };
    std::thread::spawn(move || {
        // Finishing can start once the copy ends, while the last look runs:
        // that look stops then, and the photos left wait for the shoot to be opened.
        let moving = detector.moving.clone();
        let still_wanted = move || !moving.load(Ordering::SeqCst);
        let unreadable = Mutex::default();
        follow_copy(&copying, FOLLOW_PAUSE, || {
            detector.look(&shoot_id, &still_wanted, &unreadable, false)
        });
    });
}

/// How long the detector following a copy waits when it found nothing new.
#[cfg(feature = "detector")]
const FOLLOW_PAUSE: Duration = Duration::from_secs(1);

/// Runs `pass` over a shoot a copy is still filling: again as photos land,
/// and once more after the copy ends, so the last photos copied are looked
/// at too. `pass` says how many photos it looked at; when none, the next
/// pass waits `pause`. None from `pass` (the detector cannot start) ends it:
/// trying again every `pause` would only say the same error again.
#[cfg_attr(not(feature = "detector"), allow(dead_code))]
fn follow_copy(copying: &AtomicBool, pause: Duration, mut pass: impl FnMut() -> Option<usize>) {
    loop {
        let last = !copying.load(Ordering::SeqCst);
        let Some(seen) = pass() else {
            return;
        };
        if last {
            return;
        }
        if seen == 0 {
            std::thread::sleep(pause);
        }
    }
}

/// Shoots some job is working on.
#[cfg_attr(not(feature = "detector"), allow(dead_code))]
type Busy = Arc<Mutex<HashSet<String>>>;

/// A job's hold on a shoot; let go when dropped.
#[cfg_attr(not(feature = "detector"), allow(dead_code))]
struct Claim {
    busy: Busy,
    shoot_id: String,
}

#[cfg_attr(not(feature = "detector"), allow(dead_code))]
impl Drop for Claim {
    fn drop(&mut self) {
        self.busy
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.shoot_id);
    }
}

/// Holds the shoot for one job, or None when another job holds it.
#[cfg_attr(not(feature = "detector"), allow(dead_code))]
fn claim(busy: &Busy, shoot_id: &str) -> Option<Claim> {
    let fresh = busy
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(shoot_id.to_string());
    fresh.then(|| Claim {
        busy: busy.clone(),
        shoot_id: shoot_id.to_string(),
    })
}

/// How often a job waiting for a shoot looks again.
#[cfg_attr(not(feature = "detector"), allow(dead_code))]
const CLAIM_PAUSE: Duration = Duration::from_millis(200);

/// Holds the shoot once no other job holds it, unless `still_wanted` says
/// no first: a job for a shoot opened again waits for the one it replaces
/// to stop between two photos, instead of the two looking at it together.
#[cfg_attr(not(feature = "detector"), allow(dead_code))]
fn claim_when_free(busy: &Busy, shoot_id: &str, still_wanted: &dyn Fn() -> bool) -> Option<Claim> {
    loop {
        if !still_wanted() {
            return None;
        }
        if let Some(held) = claim(busy, shoot_id) {
            return Some(held);
        }
        std::thread::sleep(CLAIM_PAUSE);
    }
}

/// Opens the library and starts what the window's commands rely on.
fn start(app: &mut tauri::App) -> anyhow::Result<()> {
    let data_dir = app
        .path()
        .app_local_data_dir()
        .map_err(|error| anyhow::anyhow!("find the app's data folder: {error}"))?;
    // The thumbnails and previews of photos on a fixed drive go to
    // that drive (`FrameScoutCache` at its root); those of photos on
    // a card or a network drive go here, or to the folder
    // FRAMESCOUT_CACHE names. They are made again when missing.
    let cache_dir = std::env::var_os("FRAMESCOUT_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| data_dir.join("cache"));
    let library = Library::open_beside_photos(&data_dir, &cache_dir)?;
    let _ = app.asset_protocol_scope().allow_directory(&cache_dir, true);
    // Leave one core for the UI and the preview requests.
    let threads =
        std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1).max(1));
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|index| format!("framescout-cache-{index}"))
        // Background jobs decode on the graphics card's JPEG engine
        // when nvJPEG is present, leaving the CPU free; a preview the
        // loupe is waiting for stays on the CPU and never queues
        // behind them.
        .start_handler(|_| {
            #[cfg(windows)]
            framescout_core::nvjpeg::set_gpu_decoding(true);
        })
        .build()?;
    #[cfg(feature = "detector")]
    let judge_folder = framescout_core::analyze::subject::clip_path(&model_roots(&data_dir));
    app.manage(AppState {
        library: Arc::new(library),
        job_generation: Arc::new(AtomicU64::new(0)),
        pool: Arc::new(pool),
        subject_model: find_subject_model(&data_dir),
        data_dir,
        import: Mutex::new(None),
        moving: Arc::new(AtomicBool::new(false)),
        export_stop: Arc::new(AtomicBool::new(false)),
        #[cfg(feature = "detector")]
        finder: Arc::new(Mutex::new(None)),
        #[cfg(feature = "detector")]
        judge: Arc::new(Mutex::new(None)),
        #[cfg(feature = "detector")]
        judge_folder,
        #[cfg(feature = "detector")]
        detecting: Busy::default(),
    });
    watch_cards(app.handle().clone());
    Ok(())
}

/// What the person is told when FrameScout cannot start, by what went
/// wrong, with the error itself below it. It is shown before the window has
/// its interface, so it cannot come from `src/strings.ts` like the rest of
/// the interface's copy.
fn startup_failure(error: &anyhow::Error) -> String {
    use framescout_core::library::{LIBRARY_BACKUP_FAILED, LIBRARY_TOO_NEW};
    let says = |prefix: &str| {
        error
            .chain()
            .any(|cause| cause.to_string().starts_with(prefix))
    };
    let what = if says(LIBRARY_TOO_NEW) {
        "这个照片库是更新版本的 FrameScout 写的，这个版本打不开它。\n\
         库没有被改动。请改用更新的 FrameScout 打开它。"
    } else if says(LIBRARY_BACKUP_FAILED) {
        "这个版本要升级照片库，升级之前要先在库旁边存一份备份，这份备份没能写下，多半是磁盘空间不够。\n\
         库没有升级，也没有被改动。腾出空间后再打开 FrameScout。"
    } else {
        "FrameScout 没能启动。"
    };
    format!("{what}\n\n详情：{error:#}")
}

/// Says why FrameScout cannot start and ends it with exit code 1. Called
/// from `setup`, which runs on the window's thread as the event loop starts:
/// the window, which has nothing to show, is hidden first.
fn refuse_to_start(app: &tauri::App, message: &str) -> ! {
    for window in app.webview_windows().values() {
        let _ = window.hide();
    }
    tell_and_close(message)
}

/// Shows `message` in a Windows message box and ends FrameScout with exit
/// code 1. A release build has no console, and a panic there closed the app
/// without a word. The box runs on a thread of its own: shown from the
/// window's thread inside the event loop, it would hand that loop's
/// messages to a handler that is still busy.
fn tell_and_close(message: &str) -> ! {
    eprintln!("{message}");
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
        };
        let message = message.to_owned();
        let _ = std::thread::spawn(move || {
            let (text, title) = (HSTRING::from(message), HSTRING::from("FrameScout"));
            // SAFETY: both strings are valid, NUL-terminated and outlive the
            // call; no owner window is given.
            unsafe {
                MessageBoxW(None, &text, &title, MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
            }
        })
        .join();
    }
    std::process::exit(1)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let ran = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            if let Err(error) = start(app) {
                // Without the library the window could only show errors.
                refuse_to_start(app, &startup_failure(&error));
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_shoots,
            car_collections,
            import_folder,
            open_shoot,
            ensure_preview,
            apply_marks,
            finish_plan,
            finish_shoot,
            last_finish,
            undo_finish,
            holding_folder,
            open_holding_folder,
            list_cards,
            card_from_folder,
            plan_card_import,
            start_card_import,
            cancel_card_import,
            card_import_running,
            shoot_photos,
            export_plan,
            export_photos,
            cancel_export,
            name_collection
        ])
        .run(tauri::generate_context!());
    // Tauri itself would not start: its window or WebView2.
    if let Err(error) = ran {
        tell_and_close(&startup_failure(&anyhow::anyhow!("{error}")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_a_newer_build_wrote_is_explained_instead_of_closing_the_app() {
        let data_dir = tempfile::tempdir().unwrap();
        let cache_dir = tempfile::tempdir().unwrap();
        drop(Library::open(data_dir.path()).unwrap());
        rusqlite::Connection::open(data_dir.path().join("library.sqlite"))
            .unwrap()
            .pragma_update(None, "user_version", 1000)
            .unwrap();

        // What `start` meets: an error to explain, not a panic.
        let error = Library::open_beside_photos(data_dir.path(), cache_dir.path())
            .err()
            .expect("refused");
        let message = startup_failure(&error);

        assert!(
            message.starts_with("这个照片库是更新版本的 FrameScout 写的"),
            "{message}"
        );
        assert!(message.contains("库没有被改动"), "{message}");
        assert!(message.contains("library.sqlite"), "{message}");
    }

    #[test]
    fn a_copy_that_could_not_be_kept_and_any_other_failure_are_explained_too() {
        use framescout_core::library::LIBRARY_BACKUP_FAILED;
        let full = anyhow::anyhow!("database or disk is full").context(format!(
            "{LIBRARY_BACKUP_FAILED}: copy library.sqlite to library.sqlite.v14-1.bak"
        ));
        let message = startup_failure(&full);
        assert!(
            message.contains("备份没能写下") && message.contains("磁盘空间"),
            "{message}"
        );
        assert!(message.contains("库没有升级"), "{message}");
        assert!(message.contains("database or disk is full"), "{message}");

        let other = startup_failure(&anyhow::anyhow!("open library database"));
        assert!(other.starts_with("FrameScout 没能启动"), "{other}");
    }

    #[test]
    fn a_copy_is_followed_until_one_look_after_it_ends() {
        let copying = AtomicBool::new(true);
        let mut passes = 0;
        follow_copy(&copying, Duration::ZERO, || {
            passes += 1;
            // Photos land in the first two passes; the copy ends in the third.
            if passes == 3 {
                copying.store(false, Ordering::SeqCst);
            }
            Some(usize::from(passes < 3))
        });
        // The third pass began while copying; a fourth looks once more after.
        assert_eq!(passes, 4);
    }

    #[test]
    fn a_detector_that_cannot_start_is_not_tried_again() {
        let copying = AtomicBool::new(true);
        let mut passes = 0;
        follow_copy(&copying, Duration::ZERO, || {
            passes += 1;
            None
        });
        assert_eq!(passes, 1);
    }

    #[test]
    fn one_job_holds_a_shoot_at_a_time() {
        let busy = Busy::default();
        let first = claim(&busy, "s").unwrap();
        assert!(claim(&busy, "s").is_none());
        assert!(claim(&busy, "other").is_some());
        assert!(claim_when_free(&busy, "s", &|| false).is_none());
        drop(first);
        assert!(claim_when_free(&busy, "s", &|| true).is_some());
    }

    #[test]
    fn without_a_model_the_app_still_opens_a_shoot() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        std::fs::write(photos_dir.path().join("a.jpg"), b"not much of a photo").unwrap();
        let library = Library::open(data_dir.path()).unwrap();
        let shoot = library.import_folder(photos_dir.path()).unwrap();

        let opened = load_shoot(&library, &shoot.id, None).unwrap();

        assert_eq!(opened.subject_model, None);
        assert_eq!(opened.photos.len(), 1);
        assert_eq!(opened.photos[0].subject, None);
        // With a model on the machine the interface is told which one.
        let model = data_dir
            .path()
            .join("models")
            .join("owlv2")
            .join("model.onnx");
        let opened = load_shoot(&library, &shoot.id, Some(&model)).unwrap();
        assert_eq!(opened.subject_model, Some("OWLv2"));
    }

    #[test]
    fn no_model_is_looked_for_in_a_build_without_the_detector() {
        let data_dir = tempfile::tempdir().unwrap();
        let model = data_dir.path().join("models").join("yolox_s.onnx");
        std::fs::create_dir_all(model.parent().unwrap()).unwrap();
        std::fs::write(&model, b"onnx").unwrap();

        let found = find_subject_model(data_dir.path());

        if cfg!(feature = "detector") {
            // `FRAMESCOUT_MODEL`, when set on this machine, comes first.
            assert!(found.is_some());
        } else {
            assert_eq!(found, None);
        }
    }
}
