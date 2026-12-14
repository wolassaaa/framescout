//! The Windows Recycle Bin: moving files in and bringing them back.
//!
//! Nothing here deletes a file. Asked to run without dialogs, the Windows
//! shell deletes for good whatever it cannot recycle (network shares, most
//! removable drives, a volume set to "remove files immediately") and reports
//! success. So every file is checked twice: [`Volume::refuses_recycle`] before
//! the shell is called, and inside the shell operation a callback stops the
//! whole batch the moment an item is not going to the bin.
//!
//! A bin that is full makes room by deleting its oldest items for good, so a
//! run must also fit into the room that is left ([`batch_refusals`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    Optical,
    RamDisk,
    Unknown,
}

/// What Windows says about the volume a file is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub root: PathBuf,
    pub kind: DriveKind,
    /// "Remove files immediately when deleted", set by the user or by policy.
    pub bin_disabled: bool,
    /// How much the bin holds, in bytes: the limit Windows records for this
    /// volume, or its default for a volume of this size. `None` when neither
    /// could be read.
    pub bin_capacity: Option<u64>,
    /// How much is in the bin already.
    pub bin_used: u64,
}

/// Why FrameScout will not touch files on a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    /// A memory card or another removable drive.
    RemovableMedia,
    /// A network share or mapped drive: no Recycle Bin.
    Network,
    /// Any other volume without a Recycle Bin (optical, RAM disk, unknown).
    NoRecycleBin,
    /// The Recycle Bin is switched off for this volume.
    BinDisabled,
    /// A file is larger than this volume's Recycle Bin.
    TooLarge,
    /// The files together are larger than the room left in this volume's
    /// Recycle Bin. A full bin deletes its oldest items for good.
    BinFull,
    /// Not running on Windows.
    Unsupported,
}

impl Volume {
    /// Camera cards are never modified. A card is removable media, or any
    /// volume with the photo under `DCIM` at its root: some card readers
    /// present the card as a fixed disk.
    pub fn is_card(&self, path: &Path) -> bool {
        self.kind == DriveKind::Removable || in_dcim(&self.root, path)
    }

    /// Why a sidecar may not be written next to `path`, if so.
    pub fn refuses_write(&self, path: &Path) -> Option<Refusal> {
        self.is_card(path).then_some(Refusal::RemovableMedia)
    }

    /// Why `path` (a file of `size` bytes) may not be moved to the bin, if so.
    pub fn refuses_recycle(&self, path: &Path, size: u64) -> Option<Refusal> {
        if self.is_card(path) {
            return Some(Refusal::RemovableMedia);
        }
        match self.kind {
            DriveKind::Fixed => {}
            DriveKind::Network => return Some(Refusal::Network),
            _ => return Some(Refusal::NoRecycleBin),
        }
        if self.bin_disabled {
            return Some(Refusal::BinDisabled);
        }
        if self.bin_capacity.is_some_and(|capacity| size > capacity) {
            return Some(Refusal::TooLarge);
        }
        None
    }

    /// Why files of `total` bytes may not go to this volume's bin in one run,
    /// if so. A full bin makes room by deleting its oldest items for good, and
    /// in a large run those are the first files of the run itself.
    pub fn refuses_recycle_total(&self, total: u64) -> Option<Refusal> {
        let room = self.bin_capacity?.saturating_sub(self.bin_used);
        (total > room).then_some(Refusal::BinFull)
    }
}

/// The size Windows gives a volume's Recycle Bin until the user sets one: a
/// tenth of the first 40 GB and a twentieth of the rest.
pub fn default_bin_capacity(volume_bytes: u64) -> u64 {
    const FIRST: u64 = 40 << 30;
    volume_bytes.min(FIRST) / 10 + volume_bytes.saturating_sub(FIRST) / 20
}

/// Why a batch may not go to the bin: one reason per file, or `None` when all
/// of it may. Each file is checked on its own and each volume's files together.
/// One refusal stops the whole batch, so that a photo is never split; a file
/// without a reason of its own gets the first one found.
pub fn batch_refusals(files: &[(&Path, u64, &Volume)]) -> Option<Vec<Refusal>> {
    let mut totals: HashMap<&Path, (u64, &Volume)> = HashMap::new();
    for (_, size, volume) in files {
        totals.entry(volume.root.as_path()).or_insert((0, volume)).0 += size;
    }
    let own: Vec<Option<Refusal>> = files
        .iter()
        .map(|(file, size, volume)| {
            volume.refuses_recycle(file, *size).or_else(|| {
                let (total, _) = totals[volume.root.as_path()];
                volume.refuses_recycle_total(total)
            })
        })
        .collect();
    let first = own.iter().flatten().next().copied()?;
    Some(
        own.into_iter()
            .map(|refusal| refusal.unwrap_or(first))
            .collect(),
    )
}

/// `path` lies under `<root>\DCIM\`, the layout every camera writes.
fn in_dcim(root: &Path, path: &Path) -> bool {
    let root = path_key(root);
    let path = path_key(path);
    path.strip_prefix(root.trim_end_matches('\\'))
        .is_some_and(|rest| rest.starts_with("\\dcim\\"))
}

/// The shell does not accept verbatim paths: `\\?\C:\x` becomes `C:\x` and
/// `\\?\UNC\server\share\x` becomes `\\server\share\x`.
pub fn plain_path(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// A path as text for comparing: plain, backslashes, lower case.
fn path_key(path: &Path) -> String {
    plain_path(path)
        .to_string_lossy()
        .replace('/', "\\")
        .to_lowercase()
}

/// What happened to one file handed to [`RecycleBin::recycle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecycleOutcome {
    /// In the bin. `bin_path` is what [`RecycleBin::restore`] needs.
    Recycled { bin_path: String },
    /// Left in place: this volume would have deleted it for good.
    Refused(Refusal),
    /// Left in place; the text says why.
    Failed(String),
    /// Left in place: an earlier file stopped the batch.
    NotAttempted,
    /// No longer at its path and not known to be in the bin. The checks in
    /// this module exist so that this never happens; it is reported, not hidden.
    Lost,
}

/// A file in the bin and the place it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinEntry {
    pub original: PathBuf,
    pub bin_path: String,
}

/// What happened to one entry handed to [`RecycleBin::restore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    Restored,
    /// Already back at its place and no longer in the bin.
    AlreadyThere,
    /// Another file now has its name; the entry stays in the bin.
    Occupied,
    /// No longer in the bin (emptied, or removed by another program).
    Gone,
    Failed(String),
}

/// The Recycle Bin as the rest of the crate sees it, so that tests can stand
/// in a volume without one.
pub trait RecycleBin: Send + Sync {
    fn volume(&self, path: &Path) -> Volume;
    /// One outcome per file, in order.
    fn recycle(&self, files: &[PathBuf]) -> Vec<RecycleOutcome>;
    /// One outcome per entry, in order.
    fn restore(&self, entries: &[BinEntry]) -> Vec<RestoreOutcome>;
    /// Where [`RecycleBin::recycle`] would put each of `files` if handed
    /// them in one call, in this order, when that can be told before the
    /// move; `None` for a file whose place cannot. A bin that answers has
    /// its moves written down before they are made, so a run that dies half
    /// way leaves nothing off the record. Two files of one call are never
    /// told the same place.
    fn places(&self, files: &[PathBuf]) -> Vec<Option<String>> {
        vec![None; files.len()]
    }
    /// The root of the volume `path` is on, when it can be told more cheaply
    /// than the whole of [`RecycleBin::volume`] (which also reads the bin's
    /// settings and contents): a caller asking about thousands of files then
    /// looks each volume up once. `None` when it cannot be told.
    fn volume_root(&self, _path: &Path) -> Option<PathBuf> {
        None
    }
}

/// The root of the volume `path` is on and what kind of drive it is: what
/// [`RecycleBin::volume`] says without the bin, quick enough to ask for
/// every file. An empty root and [`DriveKind::Unknown`] when Windows cannot
/// say, as for a drive that is not connected.
pub fn drive_of(path: &Path) -> (PathBuf, DriveKind) {
    system::drive(path)
}

/// The real Recycle Bin.
pub struct SystemBin;

impl RecycleBin for SystemBin {
    fn volume(&self, path: &Path) -> Volume {
        system::volume(path)
    }

    fn volume_root(&self, path: &Path) -> Option<PathBuf> {
        let (root, _) = drive_of(path);
        (!root.as_os_str().is_empty()).then_some(root)
    }

    fn recycle(&self, files: &[PathBuf]) -> Vec<RecycleOutcome> {
        // Files on a volume that cannot recycle, or that has no room for all
        // of them, never reach the shell.
        let mut volumes: HashMap<Option<&Path>, Volume> = HashMap::new();
        for file in files {
            volumes
                .entry(file.parent())
                .or_insert_with(|| self.volume(file));
        }
        let checked: Vec<(&Path, u64, &Volume)> = files
            .iter()
            .map(|file| {
                let size = std::fs::metadata(file).map_or(0, |metadata| metadata.len());
                (file.as_path(), size, &volumes[&file.parent()])
            })
            .collect();
        if let Some(refusals) = batch_refusals(&checked) {
            return refusals.into_iter().map(RecycleOutcome::Refused).collect();
        }
        system::recycle(files)
    }

    fn restore(&self, entries: &[BinEntry]) -> Vec<RestoreOutcome> {
        system::restore(entries)
    }
}

#[cfg(not(windows))]
mod system {
    use super::*;

    pub fn volume(_path: &Path) -> Volume {
        Volume {
            root: PathBuf::new(),
            kind: DriveKind::Unknown,
            bin_disabled: false,
            bin_capacity: None,
            bin_used: 0,
        }
    }

    pub fn drive(_path: &Path) -> (PathBuf, DriveKind) {
        (PathBuf::new(), DriveKind::Unknown)
    }

    pub fn recycle(files: &[PathBuf]) -> Vec<RecycleOutcome> {
        files
            .iter()
            .map(|_| RecycleOutcome::Refused(Refusal::Unsupported))
            .collect()
    }

    pub fn restore(entries: &[BinEntry]) -> Vec<RestoreOutcome> {
        entries
            .iter()
            .map(|_| RestoreOutcome::Failed("only available on Windows".into()))
            .collect()
    }
}

#[cfg(windows)]
mod system {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::fs;
    use std::rc::Rc;

    use windows::core::{implement, Ref, Result as ComResult, HRESULT, HSTRING, PCWSTR};
    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD,
    };
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
        IShellItem, SHCreateItemFromParsingName, SHQueryRecycleBinW, FOFX_EARLYFAILURE,
        FOFX_NOCOPYHOOKS, FOFX_RECYCLEONDELETE, FOF_NO_UI, SHQUERYRBINFO, SIGDN,
        SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };

    use super::*;

    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    const DRIVE_REMOTE: u32 = 4;
    const DRIVE_CDROM: u32 = 5;
    const DRIVE_RAMDISK: u32 = 6;

    pub fn volume(path: &Path) -> Volume {
        let (root, kind) = drive(path);
        if root.as_os_str().is_empty() {
            return Volume {
                root,
                kind,
                bin_disabled: false,
                bin_capacity: None,
                bin_used: 0,
            };
        }
        let root = root.to_string_lossy().into_owned();
        let (bin_disabled, recorded) = bin_settings(&root);
        Volume {
            bin_capacity: recorded.or_else(|| volume_size(&root).map(default_bin_capacity)),
            bin_used: bin_used(&root),
            root: PathBuf::from(root),
            kind,
            bin_disabled,
        }
    }

    /// The volume's root and kind, without its bin: two quick calls.
    pub fn drive(path: &Path) -> (PathBuf, DriveKind) {
        let mut buffer = [0u16; 1024];
        let plain = plain_path(path);
        // SAFETY: the buffer outlives the call and its length is passed along.
        let found = unsafe { GetVolumePathNameW(&HSTRING::from(plain.as_path()), &mut buffer) };
        if found.is_err() {
            return (PathBuf::new(), DriveKind::Unknown);
        }
        let root = from_wide(&buffer);
        // SAFETY: `root` is a NUL-terminated string owned by this function.
        let kind = match unsafe { GetDriveTypeW(&HSTRING::from(root.as_str())) } {
            DRIVE_FIXED => DriveKind::Fixed,
            DRIVE_REMOVABLE => DriveKind::Removable,
            DRIVE_REMOTE => DriveKind::Network,
            DRIVE_CDROM => DriveKind::Optical,
            DRIVE_RAMDISK => DriveKind::RamDisk,
            _ => DriveKind::Unknown,
        };
        (PathBuf::from(root), kind)
    }

    /// The Recycle Bin settings Explorer keeps per volume. They are read only
    /// to refuse more; a missing key means the defaults, which recycle.
    fn bin_settings(root: &str) -> (bool, Option<u64>) {
        const POLICY: &str = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
        let policy = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .any(|hive| registry_dword(hive, POLICY, "NoRecycleFiles") == Some(1));

        let mut buffer = [0u16; 64];
        // SAFETY: the buffer outlives the call and its length is passed along.
        let named = unsafe { GetVolumeNameForVolumeMountPointW(&HSTRING::from(root), &mut buffer) };
        let name = from_wide(&buffer); // \\?\Volume{GUID}\
        let guid = named
            .ok()
            .and_then(|()| Some(&name[name.find('{')?..=name.find('}')?]));
        let Some(guid) = guid else {
            return (policy, None);
        };
        let key =
            format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}");
        let nuke = registry_dword(HKEY_CURRENT_USER, &key, "NukeOnDelete") == Some(1);
        let capacity = registry_dword(HKEY_CURRENT_USER, &key, "MaxCapacity")
            .filter(|megabytes| *megabytes > 0)
            .map(|megabytes| u64::from(megabytes) * 1024 * 1024);
        (policy || nuke, capacity)
    }

    fn volume_size(root: &str) -> Option<u64> {
        let mut total = 0u64;
        // SAFETY: `total` is one u64 that outlives the call.
        unsafe { GetDiskFreeSpaceExW(&HSTRING::from(root), None, Some(&raw mut total), None) }
            .ok()
            .map(|()| total)
    }

    /// The bytes this user's Recycle Bin holds on the volume; nothing when
    /// Windows will not say, which is also what an unused bin reports.
    fn bin_used(root: &str) -> u64 {
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` outlives the call and carries its own size.
        match unsafe { SHQueryRecycleBinW(&HSTRING::from(root), &raw mut info) } {
            Ok(()) => u64::try_from(info.i64Size).unwrap_or(0),
            Err(_) => 0,
        }
    }

    fn registry_dword(hive: HKEY, key: &str, value: &str) -> Option<u32> {
        let mut data = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: `data` and `size` describe one u32 that outlives the call.
        let status = unsafe {
            RegGetValueW(
                hive,
                &HSTRING::from(key),
                &HSTRING::from(value),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut data).cast::<c_void>()),
                Some(&raw mut size),
            )
        };
        status.is_ok().then_some(data)
    }

    fn from_wide(buffer: &[u16]) -> String {
        let end = buffer
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end])
    }

    /// What the shell reported while it worked.
    #[derive(Default)]
    struct Log {
        /// The item between its "before" and "after" callbacks.
        current: Option<String>,
        /// Files (by [`path_key`]) that were not going to the bin.
        refused: Vec<String>,
        /// Source (by [`path_key`]), result, and where it now is in the bin.
        deleted: Vec<(String, HRESULT, Option<String>)>,
        /// Source in the bin and the result of moving it back.
        moved: Vec<(String, HRESULT)>,
    }

    /// Watches one shell operation. Its two jobs: stop a delete that would not
    /// go to the bin, and stop a restore that would overwrite a file.
    #[implement(IFileOperationProgressSink)]
    struct Sink {
        log: Rc<RefCell<Log>>,
    }

    fn name_of(item: Option<&IShellItem>, form: SIGDN) -> Option<String> {
        let item = item?;
        // SAFETY: the returned string is owned by us and freed below.
        unsafe {
            let name = item.GetDisplayName(form).ok()?;
            let text = name.to_string().ok();
            CoTaskMemFree(Some(name.0.cast::<c_void>()));
            text
        }
    }

    #[allow(non_snake_case)]
    impl IFileOperationProgressSink_Impl for Sink_Impl {
        fn StartOperations(&self) -> ComResult<()> {
            Ok(())
        }
        fn FinishOperations(&self, _result: HRESULT) -> ComResult<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Ref<'_, IShellItem>, _: &PCWSTR) -> ComResult<()> {
            Ok(())
        }
        fn PostRenameItem(
            &self,
            _: u32,
            _: Ref<'_, IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<'_, IShellItem>,
        ) -> ComResult<()> {
            Ok(())
        }
        fn PreMoveItem(
            &self,
            _: u32,
            item: Ref<'_, IShellItem>,
            folder: Ref<'_, IShellItem>,
            new_name: &PCWSTR,
        ) -> ComResult<()> {
            let mut log = self.log.borrow_mut();
            log.current = name_of(item.as_ref(), SIGDN_DESKTOPABSOLUTEPARSING);
            // Without dialogs the shell answers "replace" by itself. A restore
            // must never overwrite, so the destination is checked again here.
            // SAFETY: the shell passes a valid NUL-terminated name or null.
            let name = (!new_name.is_null())
                .then(|| unsafe { new_name.to_string() }.ok())
                .flatten();
            let destination = name_of(folder.as_ref(), SIGDN_FILESYSPATH)
                .zip(name)
                .map(|(folder, name)| Path::new(&folder).join(name));
            match destination {
                Some(destination) if fs::symlink_metadata(&destination).is_err() => Ok(()),
                _ => {
                    log.current = None;
                    Err(E_ABORT.into())
                }
            }
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<'_, IShellItem>,
            _: Ref<'_, IShellItem>,
            _: &PCWSTR,
            result: HRESULT,
            _: Ref<'_, IShellItem>,
        ) -> ComResult<()> {
            let mut log = self.log.borrow_mut();
            if let Some(source) = log.current.take() {
                log.moved.push((source, result));
            }
            Ok(())
        }
        fn PreCopyItem(
            &self,
            _: u32,
            _: Ref<'_, IShellItem>,
            _: Ref<'_, IShellItem>,
            _: &PCWSTR,
        ) -> ComResult<()> {
            Ok(())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<'_, IShellItem>,
            _: Ref<'_, IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<'_, IShellItem>,
        ) -> ComResult<()> {
            Ok(())
        }
        fn PreDeleteItem(&self, flags: u32, item: Ref<'_, IShellItem>) -> ComResult<()> {
            let mut log = self.log.borrow_mut();
            let source =
                name_of(item.as_ref(), SIGDN_FILESYSPATH).map(|path| path_key(Path::new(&path)));
            if (flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32) == 0 {
                // Not going to the bin: fail this delete and all that follow.
                log.refused.extend(source);
                log.current = None;
                return Err(E_ABORT.into());
            }
            log.current = source;
            Ok(())
        }
        fn PostDeleteItem(
            &self,
            _: u32,
            _: Ref<'_, IShellItem>,
            result: HRESULT,
            in_bin: Ref<'_, IShellItem>,
        ) -> ComResult<()> {
            let mut log = self.log.borrow_mut();
            if let Some(source) = log.current.take() {
                let bin_path = name_of(in_bin.as_ref(), SIGDN_DESKTOPABSOLUTEPARSING);
                log.deleted.push((source, result, bin_path));
            }
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<'_, IShellItem>, _: &PCWSTR) -> ComResult<()> {
            Ok(())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<'_, IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Ref<'_, IShellItem>,
        ) -> ComResult<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> ComResult<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> ComResult<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> ComResult<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> ComResult<()> {
            Ok(())
        }
    }

    /// Shell file operations need a single-threaded COM apartment, so each
    /// batch gets a thread of its own.
    fn in_apartment<T: Send>(work: impl FnOnce() -> T + Send) -> Result<T, String> {
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    // SAFETY: paired with CoUninitialize below, on this thread.
                    let started = unsafe {
                        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
                    };
                    if started.is_err() {
                        return Err(explain(started));
                    }
                    // Every COM object lives and dies inside `work`.
                    let result = work();
                    // SAFETY: COM was initialised above on this thread.
                    unsafe { CoUninitialize() };
                    Ok(result)
                })
                .join()
                .unwrap_or_else(|_| Err("the Recycle Bin worker stopped unexpectedly".into()))
        })
    }

    fn explain(result: HRESULT) -> String {
        let message = result.message();
        if message.is_empty() {
            format!("0x{:08X}", result.0)
        } else {
            format!("{message} (0x{:08X})", result.0)
        }
    }

    fn shell_item(path: &Path) -> ComResult<IShellItem> {
        let plain = plain_path(path);
        // SAFETY: the path string outlives the call.
        unsafe { SHCreateItemFromParsingName(&HSTRING::from(plain.as_path()), None::<&IBindCtx>) }
    }

    /// A file operation that shows nothing, stops at the first error and
    /// recycles rather than deletes. Explorer's own undo is left out on
    /// purpose: FrameScout keeps its own record.
    fn operation() -> ComResult<IFileOperation> {
        // SAFETY: plain COM calls on this thread's apartment.
        unsafe {
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            operation.SetOperationFlags(
                FOF_NO_UI | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE | FOFX_NOCOPYHOOKS,
            )?;
            Ok(operation)
        }
    }

    pub fn recycle(files: &[PathBuf]) -> Vec<RecycleOutcome> {
        in_apartment(|| recycle_here(files)).unwrap_or_else(|error| {
            files
                .iter()
                .map(|_| RecycleOutcome::Failed(error.clone()))
                .collect()
        })
    }

    fn recycle_here(files: &[PathBuf]) -> Vec<RecycleOutcome> {
        let log = Rc::new(RefCell::new(Log::default()));
        let operation = match operation() {
            Ok(operation) => operation,
            Err(error) => {
                let reason = explain(error.code());
                return files
                    .iter()
                    .map(|_| RecycleOutcome::Failed(reason.clone()))
                    .collect();
            }
        };
        let sink: IFileOperationProgressSink = Sink { log: log.clone() }.into();
        // `None`: queued. `Some`: why it never reached the shell.
        let unqueued: Vec<Option<String>> = files
            .iter()
            .map(|file| {
                if fs::symlink_metadata(file).is_err() {
                    return Some("the file is not there".into());
                }
                // SAFETY: `item` and `sink` are valid for the call.
                shell_item(file)
                    .and_then(|item| unsafe { operation.DeleteItem(&item, &sink) })
                    .err()
                    .map(|error| explain(error.code()))
            })
            .collect();
        if unqueued.iter().any(Option::is_none) {
            // The result is read per file below: the shell can report success
            // for a batch in which it skipped items.
            // SAFETY: the operation was fully set up above.
            let _ = unsafe { operation.PerformOperations() };
        }

        let log = log.borrow();
        files
            .iter()
            .zip(unqueued)
            .map(|(file, unqueued)| {
                if let Some(reason) = unqueued {
                    return RecycleOutcome::Failed(reason);
                }
                let key = path_key(file);
                let still_there = fs::symlink_metadata(file).is_ok();
                let reported = log.deleted.iter().find(|entry| entry.0 == key);
                match (still_there, reported) {
                    (false, Some((_, result, Some(bin_path)))) if result.is_ok() => {
                        RecycleOutcome::Recycled {
                            bin_path: bin_path.clone(),
                        }
                    }
                    (false, _) => RecycleOutcome::Lost,
                    (true, _) if log.refused.contains(&key) => {
                        RecycleOutcome::Refused(Refusal::NoRecycleBin)
                    }
                    (true, Some((_, result, _))) if result.is_err() => {
                        RecycleOutcome::Failed(explain(*result))
                    }
                    (true, Some(_)) => RecycleOutcome::Failed("Windows skipped this file".into()),
                    (true, None) => RecycleOutcome::NotAttempted,
                }
            })
            .collect()
    }

    pub fn restore(entries: &[BinEntry]) -> Vec<RestoreOutcome> {
        restore_with(entries, true)
    }

    /// Moves each entry back to where it came from. The bin's own small
    /// record of the deletion (its `$I` file) stays behind: the shell removes
    /// it only for Explorer's Restore command, which can show dialogs. The
    /// Recycle Bin window does not list such a record, and emptying the bin
    /// clears it.
    ///
    /// `check_place` is only ever false in the test that proves the shell
    /// callback refuses to overwrite on its own.
    pub(super) fn restore_with(entries: &[BinEntry], check_place: bool) -> Vec<RestoreOutcome> {
        in_apartment(|| restore_here(entries, check_place)).unwrap_or_else(|error| {
            entries
                .iter()
                .map(|_| RestoreOutcome::Failed(error.clone()))
                .collect()
        })
    }

    fn restore_here(entries: &[BinEntry], check_place: bool) -> Vec<RestoreOutcome> {
        let log = Rc::new(RefCell::new(Log::default()));
        let operation = match operation() {
            Ok(operation) => operation,
            Err(error) => {
                let reason = explain(error.code());
                return entries
                    .iter()
                    .map(|_| RestoreOutcome::Failed(reason.clone()))
                    .collect();
            }
        };
        let sink: IFileOperationProgressSink = Sink { log: log.clone() }.into();
        // Settled before the shell runs: everything that is not a plain
        // "in the bin, and its place is free".
        let mut settled: Vec<Option<RestoreOutcome>> = Vec::with_capacity(entries.len());
        for entry in entries {
            let there = check_place && fs::symlink_metadata(&entry.original).is_ok();
            let outcome = match (there, shell_item(Path::new(&entry.bin_path))) {
                (true, Err(_)) => Some(RestoreOutcome::AlreadyThere),
                (true, Ok(_)) => Some(RestoreOutcome::Occupied),
                (false, Err(_)) => Some(RestoreOutcome::Gone),
                (false, Ok(item)) => queue_restore(&operation, &sink, entry, &item)
                    .err()
                    .map(RestoreOutcome::Failed),
            };
            settled.push(outcome);
        }
        if settled.iter().any(Option::is_none) {
            // SAFETY: the operation was fully set up above.
            let _ = unsafe { operation.PerformOperations() };
        }

        let log = log.borrow();
        entries
            .iter()
            .zip(settled)
            .map(|(entry, settled)| {
                if let Some(outcome) = settled {
                    return outcome;
                }
                // Decided by where the file is now, not by what was reported.
                let there = fs::symlink_metadata(&entry.original).is_ok();
                let in_bin = shell_item(Path::new(&entry.bin_path)).is_ok();
                match (there, in_bin) {
                    (true, false) => RestoreOutcome::Restored,
                    (true, true) => RestoreOutcome::Occupied,
                    (false, true) => RestoreOutcome::Failed(
                        log.moved
                            .iter()
                            .find(|(source, _)| source.eq_ignore_ascii_case(&entry.bin_path))
                            .map_or_else(
                                || "stopped before reaching this file".into(),
                                |(_, result)| explain(*result),
                            ),
                    ),
                    (false, false) => RestoreOutcome::Failed(
                        "no longer in the Recycle Bin and not back at its place".into(),
                    ),
                }
            })
            .collect()
    }

    fn queue_restore(
        operation: &IFileOperation,
        sink: &IFileOperationProgressSink,
        entry: &BinEntry,
        item: &IShellItem,
    ) -> Result<(), String> {
        let (Some(parent), Some(name)) = (entry.original.parent(), entry.original.file_name())
        else {
            return Err("the original path has no folder".into());
        };
        // The folder may have been removed since; Explorer recreates it too.
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let folder = shell_item(parent).map_err(|error| explain(error.code()))?;
        // SAFETY: all three arguments are valid for the call.
        unsafe { operation.MoveItem(item, &folder, &HSTRING::from(name), sink) }
            .map_err(|error| explain(error.code()))
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    pub fn fixed_volume() -> Volume {
        Volume {
            root: PathBuf::from(r"C:\"),
            kind: DriveKind::Fixed,
            bin_disabled: false,
            bin_capacity: None,
            bin_used: 0,
        }
    }

    /// A stand-in bin: a folder that files are moved into, on a volume the
    /// test describes.
    pub struct FakeBin {
        pub volume: Volume,
        /// Lower-case name of a file that will not move, as if another
        /// program had it open. Like the real bin, the run stops there.
        pub stuck: Option<String>,
        /// No file moves at all, as when a security tool blocks every delete.
        pub stuck_all: bool,
        /// The run with this number (from 1) never returns, as when the app dies.
        pub dies_on_run: Option<usize>,
        store: tempfile::TempDir,
        next: AtomicUsize,
        runs: AtomicUsize,
    }

    impl FakeBin {
        pub fn on(volume: Volume) -> Self {
            Self {
                volume,
                stuck: None,
                stuck_all: false,
                dies_on_run: None,
                store: tempfile::tempdir().unwrap(),
                next: AtomicUsize::new(0),
                runs: AtomicUsize::new(0),
            }
        }

        /// How many times files were handed over.
        pub fn runs(&self) -> usize {
            self.runs.load(Ordering::SeqCst)
        }
    }

    impl RecycleBin for FakeBin {
        fn volume(&self, _path: &Path) -> Volume {
            self.volume.clone()
        }

        fn recycle(&self, files: &[PathBuf]) -> Vec<RecycleOutcome> {
            let run = self.runs.fetch_add(1, Ordering::SeqCst) + 1;
            assert_ne!(Some(run), self.dies_on_run, "the app dies here");
            let mut stopped = false;
            files
                .iter()
                .map(|file| {
                    if let Some(refusal) = self.volume.refuses_recycle(file, 0) {
                        return RecycleOutcome::Refused(refusal);
                    }
                    if stopped {
                        return RecycleOutcome::NotAttempted;
                    }
                    let name = file.file_name().unwrap().to_string_lossy().to_lowercase();
                    if self.stuck_all || self.stuck.as_deref() == Some(name.as_str()) {
                        stopped = true;
                        return RecycleOutcome::Failed("in use by another program".into());
                    }
                    let slot = self.next.fetch_add(1, Ordering::SeqCst);
                    let bin_path = self.store.path().join(format!("item-{slot}"));
                    match fs::rename(file, &bin_path) {
                        Ok(()) => RecycleOutcome::Recycled {
                            bin_path: bin_path.to_string_lossy().into_owned(),
                        },
                        Err(error) => RecycleOutcome::Failed(error.to_string()),
                    }
                })
                .collect()
        }

        fn restore(&self, entries: &[BinEntry]) -> Vec<RestoreOutcome> {
            entries
                .iter()
                .map(|entry| {
                    let in_bin = Path::new(&entry.bin_path).exists();
                    match (entry.original.exists(), in_bin) {
                        (true, false) => RestoreOutcome::AlreadyThere,
                        (true, true) => RestoreOutcome::Occupied,
                        (false, false) => RestoreOutcome::Gone,
                        (false, true) => match fs::rename(&entry.bin_path, &entry.original) {
                            Ok(()) => RestoreOutcome::Restored,
                            Err(error) => RestoreOutcome::Failed(error.to_string()),
                        },
                    }
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::testing::fixed_volume;
    use super::*;

    fn volume(kind: DriveKind) -> Volume {
        Volume {
            kind,
            ..fixed_volume()
        }
    }

    #[test]
    fn only_a_fixed_volume_with_a_working_bin_may_recycle() {
        let photo = Path::new(r"C:\Photos\Shanghai\IMG_0001.JPG");
        assert_eq!(fixed_volume().refuses_recycle(photo, 20 << 20), None);
        for (kind, refusal) in [
            (DriveKind::Removable, Refusal::RemovableMedia),
            (DriveKind::Network, Refusal::Network),
            (DriveKind::Optical, Refusal::NoRecycleBin),
            (DriveKind::RamDisk, Refusal::NoRecycleBin),
            (DriveKind::Unknown, Refusal::NoRecycleBin),
        ] {
            assert_eq!(
                volume(kind).refuses_recycle(photo, 1),
                Some(refusal),
                "{kind:?}"
            );
        }
        let disabled = Volume {
            bin_disabled: true,
            ..fixed_volume()
        };
        assert_eq!(
            disabled.refuses_recycle(photo, 1),
            Some(Refusal::BinDisabled)
        );
        let small = Volume {
            bin_capacity: Some(10 << 20),
            ..fixed_volume()
        };
        assert_eq!(small.refuses_recycle(photo, 10 << 20), None);
        assert_eq!(
            small.refuses_recycle(photo, (10 << 20) + 1),
            Some(Refusal::TooLarge)
        );
    }

    #[test]
    fn a_run_must_fit_into_the_room_left_in_the_bin() {
        // A full bin makes room by deleting its oldest items for good, which
        // can be the first files of the same run.
        let volume = Volume {
            bin_capacity: Some(100 << 20),
            bin_used: 60 << 20,
            ..fixed_volume()
        };
        assert_eq!(volume.refuses_recycle_total(40 << 20), None);
        assert_eq!(
            volume.refuses_recycle_total((40 << 20) + 1),
            Some(Refusal::BinFull)
        );
        let overfull = Volume {
            bin_capacity: Some(100 << 20),
            bin_used: 200 << 20,
            ..fixed_volume()
        };
        assert_eq!(overfull.refuses_recycle_total(1), Some(Refusal::BinFull));
        assert_eq!(overfull.refuses_recycle_total(0), None);
        // Without a known limit there is nothing to compare with.
        assert_eq!(fixed_volume().refuses_recycle_total(u64::MAX), None);
    }

    #[test]
    fn a_batch_is_refused_as_a_whole_when_its_volume_has_no_room_for_all_of_it() {
        let photos = Volume {
            root: PathBuf::from(r"D:\"),
            bin_capacity: Some(100),
            bin_used: 10,
            ..fixed_volume()
        };
        let system = Volume {
            bin_capacity: Some(1000),
            ..fixed_volume()
        };
        let (a, b, c) = (
            Path::new(r"D:\Photos\a.JPG"),
            Path::new(r"D:\Photos\a.CR3"),
            Path::new(r"C:\Other\c.JPG"),
        );
        // 30 + 60 fits into the 90 left on D:, and C: has its own room.
        assert_eq!(
            batch_refusals(&[(a, 30, &photos), (b, 60, &photos), (c, 900, &system)]),
            None
        );
        // One byte more on D: and nothing in the batch may move, on either volume.
        assert_eq!(
            batch_refusals(&[(a, 30, &photos), (b, 61, &photos), (c, 900, &system)]),
            Some(vec![Refusal::BinFull; 3])
        );
        // Each file fits on its own; only the total tells.
        assert_eq!(photos.refuses_recycle(b, 61), None);
        // A file with its own reason keeps it; the others get the first reason found.
        let card = Volume {
            kind: DriveKind::Removable,
            ..fixed_volume()
        };
        assert_eq!(
            batch_refusals(&[(a, 30, &photos), (c, 1, &card)]),
            Some(vec![Refusal::RemovableMedia, Refusal::RemovableMedia])
        );
    }

    #[test]
    fn the_default_bin_size_follows_the_size_of_the_volume() {
        const GB: u64 = 1 << 30;
        // Windows: a tenth of the first 40 GB and a twentieth of the rest.
        assert_eq!(default_bin_capacity(10 * GB), GB);
        assert_eq!(default_bin_capacity(40 * GB), 4 * GB);
        assert_eq!(default_bin_capacity(140 * GB), 9 * GB);
    }

    #[cfg(windows)]
    #[test]
    fn the_real_volume_says_how_much_its_bin_holds() {
        let folder = tempfile::tempdir().unwrap();
        let volume = SystemBin.volume(folder.path());
        println!("{volume:?}");
        assert_eq!(volume.kind, DriveKind::Fixed);
        assert!(
            volume.bin_capacity.is_some_and(|capacity| capacity > 0),
            "{volume:?}"
        );
    }

    #[test]
    fn memory_cards_are_never_written_or_recycled() {
        // A card in a reader that presents it as a fixed disk.
        let card = Volume {
            root: PathBuf::from(r"G:\"),
            ..fixed_volume()
        };
        for path in [
            r"G:\DCIM\100EOSR5\IMG_0001.JPG",
            r"\\?\G:\DCIM\100EOSR5\IMG_0001.JPG",
            r"g:\dcim\100EOSR5\IMG_0001.JPG",
        ] {
            let path = Path::new(path);
            assert_eq!(
                card.refuses_write(path),
                Some(Refusal::RemovableMedia),
                "{path:?}"
            );
            assert_eq!(card.refuses_recycle(path, 1), Some(Refusal::RemovableMedia));
        }
        // A copy of a card deeper in a working disk is an ordinary folder.
        for path in [
            r"G:\F1\DCIM\100EOSR5\IMG_0001.JPG",
            r"G:\DCIMX\IMG_0001.JPG",
        ] {
            assert_eq!(card.refuses_write(Path::new(path)), None, "{path}");
        }
        let stick = volume(DriveKind::Removable);
        assert_eq!(
            stick.refuses_write(Path::new(r"C:\Photos\IMG_0001.JPG")),
            Some(Refusal::RemovableMedia)
        );
        // A network share has no bin but may hold sidecars.
        let share = volume(DriveKind::Network);
        assert_eq!(share.refuses_write(Path::new(r"C:\Photos\IMG_1.JPG")), None);
    }

    #[test]
    fn verbatim_paths_become_plain() {
        for (verbatim, plain) in [
            (r"\\?\D:\Photos\a.jpg", r"D:\Photos\a.jpg"),
            (r"\\?\UNC\nas\photos\a.jpg", r"\\nas\photos\a.jpg"),
            (r"D:\Photos\a.jpg", r"D:\Photos\a.jpg"),
        ] {
            assert_eq!(plain_path(Path::new(verbatim)), PathBuf::from(plain));
        }
    }

    /// Files for the tests against the real Recycle Bin. They only ever live
    /// in a temporary folder and are named so that a leftover is recognisable.
    #[cfg(windows)]
    fn test_files(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        [
            "framescout-test.JPG",
            "framescout-test.CR3",
            "framescout-test.xmp",
        ]
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let path = folder.join(name);
            let bytes = vec![index as u8 + 1; 4096 * (index + 1)];
            fs::write(&path, &bytes).unwrap();
            (path, bytes)
        })
        .collect()
    }

    #[cfg(windows)]
    #[test]
    fn real_bin_takes_files_and_gives_them_back_unchanged() {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let files = test_files(&root);
        let paths: Vec<PathBuf> = files.iter().map(|(path, _)| path.clone()).collect();

        if let Some(refusal) = SystemBin.volume(&paths[0]).refuses_recycle(&paths[0], 1) {
            // The temporary folder is on a volume without a bin: then nothing may move.
            let outcomes = SystemBin.recycle(&paths);
            assert!(outcomes
                .iter()
                .all(|outcome| *outcome == RecycleOutcome::Refused(refusal)));
            assert!(files
                .iter()
                .all(|(path, bytes)| &fs::read(path).unwrap() == bytes));
            return;
        }

        let outcomes = SystemBin.recycle(&paths);
        let entries: Vec<BinEntry> = paths
            .iter()
            .zip(&outcomes)
            .map(|(path, outcome)| match outcome {
                RecycleOutcome::Recycled { bin_path } => BinEntry {
                    original: path.clone(),
                    bin_path: bin_path.clone(),
                },
                other => panic!("{}: {other:?}", path.display()),
            })
            .collect();
        for entry in &entries {
            assert!(!entry.original.exists(), "{entry:?} left its place");
            assert!(
                entry.bin_path.to_lowercase().contains("$recycle.bin"),
                "{entry:?} is in the bin"
            );
            assert!(Path::new(&entry.bin_path).exists(), "{entry:?} exists");
        }

        // A file that took a recycled file's name must not be overwritten.
        fs::write(&paths[2], b"newer").unwrap();
        let restored = SystemBin.restore(&entries);
        assert_eq!(
            restored,
            vec![
                RestoreOutcome::Restored,
                RestoreOutcome::Restored,
                RestoreOutcome::Occupied
            ]
        );
        assert_eq!(fs::read(&paths[2]).unwrap(), b"newer");
        assert!(Path::new(&entries[2].bin_path).exists());
        // Even with the check before the shell call out of the way, the
        // callback inside the shell operation refuses to overwrite.
        assert_eq!(
            system::restore_with(&entries[2..], false),
            vec![RestoreOutcome::Occupied]
        );
        assert_eq!(fs::read(&paths[2]).unwrap(), b"newer");
        assert!(Path::new(&entries[2].bin_path).exists());
        fs::remove_file(&paths[2]).unwrap();
        assert_eq!(
            SystemBin.restore(&entries[2..]),
            vec![RestoreOutcome::Restored]
        );

        for ((path, bytes), entry) in files.iter().zip(&entries) {
            assert_eq!(&fs::read(path).unwrap(), bytes, "{}", path.display());
            assert!(
                !Path::new(&entry.bin_path).exists(),
                "{entry:?} left the bin"
            );
        }
        // Restoring twice finds everything in place.
        assert!(SystemBin
            .restore(&entries)
            .iter()
            .all(|outcome| *outcome == RestoreOutcome::AlreadyThere));
    }

    /// The same folder reached as a network path, where there is no bin.
    #[cfg(windows)]
    fn as_network_path(path: &Path) -> Option<PathBuf> {
        let plain = plain_path(path);
        let text = plain.to_str()?;
        let (drive, rest) = text.split_once(":\\")?;
        let share = PathBuf::from(format!(r"\\localhost\{drive}$\{rest}"));
        share.exists().then_some(share)
    }

    #[cfg(windows)]
    #[test]
    fn a_network_path_is_refused_and_the_files_stay() {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let files = test_files(&root);
        let Some(share) = as_network_path(&root) else {
            eprintln!("skipped: this machine has no loopback share for the temporary folder");
            return;
        };
        let paths: Vec<PathBuf> = files
            .iter()
            .map(|(path, _)| share.join(path.file_name().unwrap()))
            .collect();

        assert_eq!(SystemBin.volume(&paths[0]).kind, DriveKind::Network);
        let outcomes = SystemBin.recycle(&paths);
        assert!(
            outcomes
                .iter()
                .all(|outcome| *outcome == RecycleOutcome::Refused(Refusal::Network)),
            "{outcomes:?}"
        );
        assert!(files
            .iter()
            .all(|(path, bytes)| &fs::read(path).unwrap() == bytes));

        // The last line of defence, with the volume check out of the way: the
        // shell itself must be stopped before it deletes for good.
        let outcomes = system::recycle(&paths);
        eprintln!("shell on a network path: {outcomes:?}");
        assert!(
            outcomes.iter().all(|outcome| matches!(
                outcome,
                RecycleOutcome::Refused(_) | RecycleOutcome::NotAttempted
            )),
            "{outcomes:?}"
        );
        assert!(files
            .iter()
            .all(|(path, bytes)| &fs::read(path).unwrap() == bytes));
    }

    /// How fast the real bin takes and returns files. Run by hand:
    /// `cargo test -p framescout-core --release timing -- --ignored --nocapture`
    #[cfg(windows)]
    #[test]
    #[ignore = "moves 300 temporary files through the real Recycle Bin, to measure"]
    fn timing_of_the_real_bin() {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let paths: Vec<PathBuf> = (0..100)
            .flat_map(|photo| {
                ["JPG", "CR3", "xmp"]
                    .map(|extension| root.join(format!("framescout-timing-{photo:03}.{extension}")))
            })
            .collect();
        for path in &paths {
            fs::write(path, vec![7u8; 64 * 1024]).unwrap();
        }
        if SystemBin
            .volume(&paths[0])
            .refuses_recycle(&paths[0], 1)
            .is_some()
        {
            eprintln!("skipped: the temporary folder's volume has no Recycle Bin");
            return;
        }

        let started = std::time::Instant::now();
        let outcomes = SystemBin.recycle(&paths);
        let recycled = started.elapsed();
        let entries: Vec<BinEntry> = paths
            .iter()
            .zip(outcomes)
            .map(|(path, outcome)| match outcome {
                RecycleOutcome::Recycled { bin_path } => BinEntry {
                    original: path.clone(),
                    bin_path,
                },
                other => panic!("{}: {other:?}", path.display()),
            })
            .collect();
        let started = std::time::Instant::now();
        let restored = SystemBin.restore(&entries);
        let returned = started.elapsed();
        assert!(restored
            .iter()
            .all(|outcome| *outcome == RestoreOutcome::Restored));
        assert!(paths.iter().all(|path| path.exists()));
        eprintln!(
            "{} files: to the bin in {recycled:.2?} ({:.1} ms each), back in {returned:.2?} ({:.1} ms each)",
            paths.len(),
            recycled.as_secs_f64() * 1000.0 / paths.len() as f64,
            returned.as_secs_f64() * 1000.0 / paths.len() as f64,
        );
    }
}
