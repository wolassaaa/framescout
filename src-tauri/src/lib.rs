//! Tauri shell: thin commands over `framescout_core::Library`, plus a
//! background job that fills the thumbnail and preview cache.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use framescout_core::{
    DerivedKind, FinishOptions, FinishPlan, FinishReport, FinishSummary, Library, MarkUpdate,
    Photo, Shoot, SystemBin, UndoReport,
};
use rayon::prelude::*;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

struct AppState {
    library: Arc<Library>,
    /// Bumped whenever a shoot is opened; older cache jobs stop early.
    job_generation: Arc<AtomicU64>,
    pool: Arc<rayon::ThreadPool>,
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
                    match library.ensure_all(id) {
                        Ok((thumb, preview)) => {
                            for (kind, path) in [("thumb", thumb), ("preview", preview)] {
                                let _ = app.emit(
                                    "derived",
                                    DerivedEvent {
                                        photo_id: id.clone(),
                                        kind,
                                        path: path.to_string_lossy().into_owned(),
                                    },
                                );
                            }
                        }
                        Err(error) => eprintln!("derive {id}: {error:#}"),
                    }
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
                .build()?;
            app.manage(AppState {
                library: Arc::new(library),
                job_generation: Arc::new(AtomicU64::new(0)),
                pool: Arc::new(pool),
            });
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
            undo_finish
        ])
        .run(tauri::generate_context!())
        .expect("error while running FrameScout");
}
