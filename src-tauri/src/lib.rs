//! Tauri shell: thin commands over `framescout_core::Library`, plus a
//! background job that fills the thumbnail and preview cache and measures
//! each photo for the quick sharpness pass, a watcher that
//! notices memory cards, and the card import job.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use framescout_core::analyze::Score;
use framescout_core::ingest;
use framescout_core::{
    Card, CopyPlan, CopyProgress, CopyReport, DerivedKind, FinishOptions, FinishPlan, FinishReport,
    FinishSummary, Library, MarkUpdate, Photo, Shoot, SystemBin, UndoReport,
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

#[tauri::command]
fn list_shoots(state: State<'_, AppState>) -> CommandResult<Vec<Shoot>> {
    state.library.shoots().map_err(to_message)
}

#[tauri::command]
async fn import_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> CommandResult<OpenedShoot> {
    let library = state.library.clone();
    let shoot =
        tauri::async_runtime::spawn_blocking(move || library.import_folder(&PathBuf::from(path)))
            .await
            .map_err(|error| error.to_string())?
            .map_err(to_message)?;
    open(&app, &state, shoot)
}

#[tauri::command]
fn open_shoot(
    app: AppHandle,
    state: State<'_, AppState>,
    shoot_id: String,
) -> CommandResult<OpenedShoot> {
    let shoot = state
        .library
        .shoot(&shoot_id)
        .map_err(to_message)?
        .ok_or_else(|| format!("unknown shoot {shoot_id}"))?;
    open(&app, &state, shoot)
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
fn apply_marks(state: State<'_, AppState>, updates: Vec<MarkUpdate>) -> CommandResult<()> {
    state.library.apply_marks(&updates).map_err(to_message)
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

/// What finishing the shoot would do. Changes nothing.
#[tauri::command]
async fn finish_plan(state: State<'_, AppState>, shoot_id: String) -> CommandResult<FinishPlan> {
    let library = state.library.clone();
    blocking(move || library.finish_plan(&shoot_id, &SystemBin)).await
}

/// Moves rejects to the Recycle Bin and writes sidecars, as the options say.
/// The interface calls this only after the user has confirmed the plan.
#[tauri::command]
async fn finish_shoot(
    state: State<'_, AppState>,
    shoot_id: String,
    options: FinishOptions,
) -> CommandResult<FinishReport> {
    // Stop filling the cache for photos that are about to leave.
    state.job_generation.fetch_add(1, Ordering::SeqCst);
    let library = state.library.clone();
    blocking(move || library.finish(&shoot_id, &options, &SystemBin)).await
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

/// Takes a finishing run back: files return from the Recycle Bin, sidecars
/// return to what they were.
#[tauri::command]
async fn undo_finish(state: State<'_, AppState>, batch_id: String) -> CommandResult<UndoReport> {
    let library = state.library.clone();
    blocking(move || library.undo_finish(&batch_id, &SystemBin)).await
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
        *running = Some((label.clone(), stop.clone()));
    }
    let library = state.library.clone();
    let pool = state.pool.clone();
    let data_dir = state.data_dir.clone();
    std::thread::spawn(move || {
        let mut shoot_id: Option<String> = None;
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
                &stop,
                &mut shoot_id,
            )
        }))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("the copy stopped on an internal error")));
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
    stop: &AtomicBool,
    shoot_id: &mut Option<String>,
) -> anyhow::Result<CopyReport> {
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
        let (app, library) = (app.clone(), library.clone());
        pool.spawn(move || {
            ids.par_iter()
                .for_each(|id| derive_and_announce(&app, &library, id));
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
fn shoot_photos(state: State<'_, AppState>, shoot_id: String) -> CommandResult<OpenedShoot> {
    let shoot = state
        .library
        .shoot(&shoot_id)
        .map_err(to_message)?
        .ok_or_else(|| format!("unknown shoot {shoot_id}"))?;
    let photos = state.library.photos(&shoot.id).map_err(to_message)?;
    Ok(OpenedShoot { shoot, photos })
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
fn derive_and_announce(app: &AppHandle, library: &Library, id: &str) {
    let (thumb, preview) = match library.prepare(id) {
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
            match library.ensure_all(id) {
                Ok(paths) => paths,
                Err(error) => {
                    eprintln!("derive {id}: {error:#}");
                    return;
                }
            }
        }
    };
    for (kind, path) in [("thumb", thumb), ("preview", preview)] {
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

fn open(app: &AppHandle, state: &State<'_, AppState>, shoot: Shoot) -> CommandResult<OpenedShoot> {
    let photos = state.library.photos(&shoot.id).map_err(to_message)?;
    start_cache_job(app.clone(), state, &shoot.id, &photos);
    Ok(OpenedShoot { shoot, photos })
}

/// How many photos are processed together. Batches run in capture order, so
/// the first screen of the grid fills first; photos inside a batch run in
/// parallel.
const CACHE_BATCH: usize = 48;

/// Generates thumbnail and preview for every photo, one source read each.
/// The loupe asks for its own previews on demand, so it never waits on this.
fn start_cache_job(app: AppHandle, state: &State<'_, AppState>, shoot_id: &str, photos: &[Photo]) {
    let generation = state.job_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let current = state.job_generation.clone();
    let library = state.library.clone();
    let pool = state.pool.clone();
    let shoot_id = shoot_id.to_string();
    let ids: Vec<String> = photos.iter().map(|photo| photo.id.clone()).collect();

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
            pool.install(|| {
                batch.par_iter().for_each(|id| {
                    derive_and_announce(&app, &library, id);
                    done.fetch_add(1, Ordering::Relaxed);
                });
            });
            emit_progress(done.load(Ordering::Relaxed));
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_local_data_dir()?;
            let library = Library::open(&data_dir)?;
            // Leave one core for the UI and the preview requests.
            let threads = std::thread::available_parallelism()
                .map_or(2, |n| n.get().saturating_sub(1).max(1));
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
            app.manage(AppState {
                library: Arc::new(library),
                job_generation: Arc::new(AtomicU64::new(0)),
                pool: Arc::new(pool),
                data_dir,
                import: Mutex::new(None),
            });
            watch_cards(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_shoots,
            import_folder,
            open_shoot,
            ensure_preview,
            apply_marks,
            finish_plan,
            finish_shoot,
            last_finish,
            undo_finish,
            list_cards,
            card_from_folder,
            plan_card_import,
            start_card_import,
            cancel_card_import,
            card_import_running,
            shoot_photos
        ])
        .run(tauri::generate_context!())
        .expect("error while running FrameScout");
}
