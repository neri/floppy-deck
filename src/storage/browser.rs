//! Walk folders on the SD card and build a list of image files.

use core::fmt::Write;
use core::ops::ControlFlow;

use core::cell::RefCell;

use embedded_sdmmc::{
    Block, BlockDevice, BlockIdx, DirEntry, LfnBuffer, Mode, RawDirectory, RawFile, RawVolume,
    ShortFileName, TimeSource, Timestamp, VolumeIdx, VolumeManager,
};
use heapless::{String, Vec};

use crate::config::{self, IMAGE_PATH_PREFIX, ImagePath, MAX_LFN_BYTES};

use super::DiskError;
use super::exfat::{Exfat, Shared};
use super::fat::BLOCK;
use super::geometry::{self, Format};
use super::image::{EntryId, RawBlocks};
use exfat_embedded::{Directory, DirectoryEntry};

/// Maximum number of entries handled per folder. Extra entries are not shown.
pub const MAX_ENTRIES: usize = 128;
/// Maximum display name length in bytes.
pub const NAME_LEN: usize = 64;
/// Maximum folder depth that can be navigated.
pub const MAX_DEPTH: usize = 8;

/// Entry kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    /// The parent folder ("..").
    Parent,
    Dir,
    /// Single-sector candidate. Check the signature on insert.
    BootSector,
    /// Raw image candidate of a supported size.
    Image(&'static Format),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub kind: EntryKind,
    /// Display name (LFN; non-ASCII characters become '?').
    pub name: String<NAME_LEN>,
    /// 8.3 name (used to open files and folders).
    short: Option<ShortFileName>,
    pub size: u32,
    /// Read-only attribute. The image is write-protected when inserted.
    pub read_only: bool,
    /// Identity within the mounted volume.
    pub id: EntryId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageError {
    /// No card, or the card does not respond.
    NoCard,
    /// exFAT cannot create or resize the settings file.
    ConfigUnavailable,
    /// Cannot be read as FAT, or a file or folder was not found.
    Fs,
}

impl<E: core::error::Error> From<embedded_sdmmc::Error<E>> for StorageError {
    fn from(e: embedded_sdmmc::Error<E>) -> Self {
        log::warn!("SD error: {:?}", e);
        match e {
            embedded_sdmmc::Error::DeviceError(_) => StorageError::NoCard,
            _ => StorageError::Fs,
        }
    }
}

/// There is no RTC, so file timestamps are fixed (2026-01-01 00:00).
pub struct FixedTime;

impl TimeSource for FixedTime {
    fn get_timestamp(&self) -> Timestamp {
        Timestamp {
            year_since_1970: 56,
            zero_indexed_month: 0,
            zero_indexed_day: 0,
            hours: 0,
            minutes: 0,
            seconds: 0,
        }
    }
}

// Keep large exFAT directory handles only for the current path, never for 128 rows.
#[derive(Clone, Copy)]
#[allow(clippy::large_enum_variant)]
enum DirKey {
    Fat(ShortFileName),
    Exfat(Directory),
}

/// A folder opened along the way (one level of the path).
struct PathItem {
    key: DirKey,
    name: String<NAME_LEN>,
}

/// An image selected in a particular folder, even if the UI later navigates elsewhere.
pub struct ImageSelection {
    pub entry: Entry,
    folders: Vec<DirKey, MAX_DEPTH>,
}

// The browser is statically allocated. Keep the workspace inline on this heapless target.
#[allow(clippy::large_enum_variant)]
enum Volume<D: 'static> {
    Unmounted,
    Fat(RawVolume),
    Exfat(Exfat<D>),
}

pub struct Browser<D: BlockDevice + 'static> {
    vm: VolumeManager<Shared<D>, FixedTime>,
    volume: Volume<D>,
    path: Vec<PathItem, MAX_DEPTH>,
    entries: Vec<Entry, MAX_ENTRIES>,
    /// Whether some entries were not shown because the limit was exceeded.
    truncated: bool,
}

impl<D: BlockDevice> Browser<D>
where
    D::Error: core::error::Error,
{
    pub fn new(device: &'static D) -> Self {
        Self {
            vm: VolumeManager::new(Shared(device), FixedTime),
            volume: Volume::Unmounted,
            path: Vec::new(),
            entries: Vec::new(),
            truncated: false,
        }
    }

    /// Access the block device (SD card).
    pub fn device<R>(&self, f: impl FnOnce(&D) -> R) -> R {
        self.vm.device(|d| f(d.0))
    }

    pub fn is_exfat(&self) -> bool {
        matches!(self.volume, Volume::Exfat(_))
    }

    fn mount(&mut self) -> Result<(), StorageError> {
        if matches!(self.volume, Volume::Unmounted) {
            self.volume = match Exfat::probe(self.vm.device(|d| d.0))? {
                Some(fs) => Volume::Exfat(fs),
                None => Volume::Fat(self.vm.open_raw_volume(VolumeIdx(0))?),
            };
        }
        Ok(())
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn is_root(&self) -> bool {
        self.path.is_empty()
    }

    /// Current path ("/FLOPPY/GAMES" etc.).
    pub fn path_string(&self) -> String<128> {
        let mut s = String::new();
        if self.path.is_empty() {
            let _ = s.push('/');
        }
        for item in &self.path {
            let _ = write!(s, "/{}", item.name);
        }
        s
    }

    pub fn select_image(&self, entry: Entry) -> ImageSelection {
        ImageSelection {
            entry,
            folders: self.folders(self.path.len()),
        }
    }

    /// Read the original names of the selected file and its parent folders for persistence.
    pub fn image_path(
        &mut self,
        selection: &ImageSelection,
        path: &mut ImagePath,
    ) -> Result<(), StorageError> {
        path.clear();
        path.push_str(IMAGE_PATH_PREFIX)
            .map_err(|_| StorageError::Fs)?;
        for (depth, key) in selection.folders.iter().enumerate() {
            self.append_path_name(&selection.folders[..depth], path, |entry| {
                if entry.kind != EntryKind::Dir {
                    return false;
                }
                match key {
                    DirKey::Fat(short) => entry.short == Some(*short),
                    DirKey::Exfat(dir) => matches!(
                        entry.id, EntryId::Exfat { first_cluster, .. } if first_cluster == dir.first_cluster
                    ),
                }
            })?;
        }
        self.append_path_name(&selection.folders, path, |entry| {
            entry.id == selection.entry.id
        })
    }

    fn append_path_name(
        &mut self,
        folders: &[DirKey],
        path: &mut ImagePath,
        matches: impl Fn(&Entry) -> bool,
    ) -> Result<(), StorageError> {
        self.find_unique(folders, |entry, name, _| {
            matches(&entry).then(|| config::append_image_name(path, name))
        })?
        .ok_or(StorageError::Fs)?
        .map_err(|_| StorageError::Fs)
    }

    /// Resolve every component of a saved image path, using the current entry for the image.
    pub fn find_image(&mut self, path: &str) -> Result<Option<ImageSelection>, StorageError> {
        let (encoded, path) = match path.strip_prefix(IMAGE_PATH_PREFIX) {
            Some(path) => (true, path),
            None => (false, path),
        };
        let mut components = path.strip_prefix('/').unwrap_or(path).split('/').peekable();
        let mut folders = Vec::<DirKey, MAX_DEPTH>::new();
        let mut ui_path = Vec::<PathItem, MAX_DEPTH>::new();
        while let Some(part) = components.next() {
            let decoded;
            let name = if encoded {
                let Some(value) = config::decode_image_name(part) else {
                    return Ok(None);
                };
                decoded = value;
                decoded.as_str()
            } else {
                part
            };
            if name.is_empty() {
                return Ok(None);
            }
            let folder = components.peek().is_some();
            let found = self.find_unique(&folders, |entry, original, dir| {
                let legacy = !encoded
                    && entry.short.is_some_and(|short| {
                        entry.name.eq_ignore_ascii_case(name)
                            || (folder && short_name_matches(&short, name))
                    });
                ((entry.kind == EntryKind::Dir) == folder
                    && (original.eq_ignore_ascii_case(name) || legacy))
                    .then_some((entry, dir))
            })?;
            let Some((entry, dir)) = found else {
                return Ok(None);
            };
            if !folder {
                self.path = ui_path;
                self.refresh()?;
                return Ok(Some(ImageSelection { entry, folders }));
            }
            let key = dir.ok_or(StorageError::Fs)?;
            if folders.push(key).is_err() {
                return Ok(None);
            }
            let _ = ui_path.push(PathItem {
                key,
                name: entry.name,
            });
        }
        Ok(None)
    }

    /// Find a unique match throughout the directory, including entries beyond the UI list limit.
    fn find_unique<T>(
        &mut self,
        folders: &[DirKey],
        mut select: impl FnMut(Entry, &str, Option<DirKey>) -> Option<T>,
    ) -> Result<Option<T>, StorageError> {
        let mut found = None;
        self.visit(folders, |entry, name, dir| {
            if let Some(value) = select(entry, name, dir)
                && found.replace(value).is_some()
            {
                found = None;
                return false;
            }
            true
        })?;
        Ok(found)
    }

    fn visit(
        &mut self,
        folders: &[DirKey],
        mut visitor: impl FnMut(Entry, &str, Option<DirKey>) -> bool,
    ) -> Result<(), StorageError> {
        self.mount()?;
        if let Volume::Exfat(fs) = &mut self.volume {
            let dir = match folders.last() {
                Some(DirKey::Exfat(dir)) => Some(*dir),
                Some(_) => return Err(StorageError::Fs),
                None => None,
            };
            return fs.visit(dir, |de, name| {
                exfat_entry(de, name)
                    .is_none_or(|entry| visitor(entry, name, de.directory().map(DirKey::Exfat)))
            });
        }
        self.scan_names(folders, |de, name, long| {
            let dir = de.attributes.is_directory().then_some(DirKey::Fat(de.name));
            to_entry(de, long).is_none_or(|entry| visitor(entry, name, dir))
        })
    }

    fn scan_names(
        &mut self,
        folders: &[DirKey],
        mut select: impl FnMut(&DirEntry, &str, Option<&str>) -> bool,
    ) -> Result<(), StorageError> {
        let mut storage = [0; MAX_LFN_BYTES];
        let mut lfn = LfnBuffer::new(&mut storage);
        self.with_folders(folders, |vm, dir| {
            vm.iterate_dir_lfn(dir, &mut lfn, |de, long| {
                let mut short = String::<24>::new();
                let name = long.unwrap_or_else(|| {
                    let _ = write!(short, "{}", de.name);
                    short.as_str()
                });
                if !select(de, name, long) {
                    return ControlFlow::Break(());
                }
                ControlFlow::Continue(())
            })
        })
    }

    /// Reopen the card (e.g. after reinsertion). The path returns to the root.
    pub fn reset(&mut self) {
        if let Volume::Fat(v) = self.volume {
            let _ = self.vm.close_volume(v);
        }
        self.volume = Volume::Unmounted;
        self.path.clear();
        self.entries.clear();
        self.truncated = false;
    }

    /// Move to a path like "/FLOPPY/GAMES". Stops where a component is not found.
    /// Names may match by LFN or 8.3 and are compared case-insensitively.
    pub fn go_to(&mut self, path: &str) -> Result<(), StorageError> {
        self.path.clear();
        self.refresh()?;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let found = self.entries.iter().position(|e| {
                e.kind == EntryKind::Dir
                    && (e.name.eq_ignore_ascii_case(part)
                        || e.short.is_some_and(|s| short_name_matches(&s, part)))
            });
            match found {
                Some(i) => self.enter(i)?,
                None => {
                    log::info!("Folder {} not found", part);
                    break;
                }
            }
        }
        Ok(())
    }

    /// Enter the `index`-th entry of the listing (into a folder, or up for "..").
    pub fn enter(&mut self, index: usize) -> Result<(), StorageError> {
        let Some(entry) = self.entries.get(index) else {
            return Ok(());
        };
        match entry.kind {
            EntryKind::Parent => self.leave(),
            EntryKind::Dir => {
                let name = entry.name.clone();
                let key = if let Some(short) = entry.short {
                    DirKey::Fat(short)
                } else {
                    let id = entry.id;
                    self.find_unique(&self.folders(self.path.len()), |e, _, dir| {
                        dir.filter(|_| e.id == id)
                    })?
                    .ok_or(StorageError::Fs)?
                };
                let item = PathItem { key, name };
                if self.path.push(item).is_err() {
                    log::warn!("Folder nesting too deep");
                    return Ok(());
                }
                let result = self.refresh();
                if result.is_err() {
                    // Remove the folder that could not be entered from the path
                    self.path.pop();
                }
                result
            }
            EntryKind::BootSector | EntryKind::Image(_) => Ok(()),
        }
    }

    /// Go back to the parent folder.
    pub fn leave(&mut self) -> Result<(), StorageError> {
        if self.path.pop().is_some() {
            self.refresh()?;
        }
        Ok(())
    }

    /// Reload the current folder.
    pub fn refresh(&mut self) -> Result<(), StorageError> {
        let mut entries: Vec<Entry, MAX_ENTRIES> = Vec::new();
        let mut truncated = false;
        if !self.path.is_empty() {
            let _ = entries.push(Entry {
                kind: EntryKind::Parent,
                name: String::try_from("..").unwrap_or_default(),
                short: None,
                size: 0,
                read_only: false,
                id: EntryId::Fat {
                    dir_block: 0,
                    dir_offset: 0,
                },
            });
        }

        self.visit(&self.folders(self.path.len()), |entry, _, _| {
            truncated = entries.push(entry).is_err();
            !truncated
        })?;

        entries.sort_unstable_by(|a, b| sort_key(a).cmp(&sort_key(b)).then_with(|| cmp_name(a, b)));
        self.entries = entries;
        self.truncated = truncated;
        Ok(())
    }

    /// Read the file `name` (8.3 format) at the SD root into `buf`. Returns the number of bytes read.
    pub fn read_root_file(&mut self, name: &str, buf: &mut [u8]) -> Result<usize, StorageError> {
        self.mount()?;
        if let Volume::Exfat(fs) = &mut self.volume {
            return fs.read_config(name, buf);
        }
        self.with_dir(0, |vm, dir| {
            let file = vm.open_file_in_dir(dir, name, Mode::ReadOnly)?;
            let mut total = 0;
            let result = loop {
                match vm.read(file, &mut buf[total..]) {
                    Ok(0) => break Ok(total),
                    Ok(n) => {
                        total += n;
                        if total == buf.len() {
                            break Ok(total);
                        }
                    }
                    Err(e) => break Err(e),
                }
            };
            let _ = vm.close_file(file);
            result
        })
    }

    /// Recreate a FAT config or overwrite an existing exFAT config in place.
    pub fn write_root_file(&mut self, name: &str, data: &[u8]) -> Result<(), StorageError> {
        self.mount()?;
        if let Volume::Exfat(fs) = &mut self.volume {
            return fs.save_config(name, data);
        }
        self.with_dir(0, |vm, dir| {
            let file = vm.open_file_in_dir(dir, name, Mode::ReadWriteCreateOrTruncate)?;
            let result = vm.write(file, data);
            let closed = vm.close_file(file);
            result.and(closed)
        })
    }

    /// Count names that are absent from the UI too, e.g. an incomplete NEW001.IMG.
    pub fn next_image_number(&mut self) -> Result<Option<u16>, StorageError> {
        let mut used = [0u8; 125];
        let mut mark = |name: &str| {
            let bytes = name.as_bytes();
            if bytes.len() == 10
                && bytes[..3].eq_ignore_ascii_case(b"NEW")
                && bytes[6..].eq_ignore_ascii_case(b".IMG")
                && bytes[3..6].iter().all(u8::is_ascii_digit)
            {
                let n = bytes[3..6]
                    .iter()
                    .fold(0usize, |n, b| n * 10 + usize::from(b - b'0'));
                used[n / 8] |= 1 << (n % 8);
            }
        };
        let folders = self.folders(self.path.len());
        self.scan_names(&folders, |de, name, long| {
            mark(name);
            if long.is_some() {
                let mut short = String::<24>::new();
                let _ = write!(short, "{}", de.name);
                mark(&short);
            }
            true
        })?;
        Ok((1..=999)
            .find(|&n| used[n / 8] & (1 << (n % 8)) == 0)
            .map(|n| n as u16))
    }

    /// Create a new file `name` (8.3 format) in the current folder and open it for writing.
    /// Write to it incrementally with [`Self::write_open_file`] and close it with [`Self::close_created_file`].
    pub fn create_file(&mut self, name: &str) -> Result<RawFile, StorageError> {
        let depth = self.path.len();
        self.with_dir(depth, |vm, dir| {
            vm.open_file_in_dir(dir, name, Mode::ReadWriteCreate)
        })
    }

    /// Append to the file opened with [`Self::create_file`].
    pub fn write_open_file(&mut self, file: RawFile, data: &[u8]) -> Result<(), StorageError> {
        Ok(self.vm.write(file, data)?)
    }

    /// Close the file opened with [`Self::create_file`] and reload the listing.
    pub fn close_created_file(&mut self, file: RawFile) -> Result<(), StorageError> {
        self.vm.close_file(file)?;
        self.refresh()
    }

    /// Open the folder at level `depth` of the current path (0 = root), call `f`, then close what was opened.
    fn with_dir<R>(
        &mut self,
        depth: usize,
        f: impl FnOnce(
            &VolumeManager<Shared<D>, FixedTime>,
            RawDirectory,
        ) -> Result<R, embedded_sdmmc::Error<D::Error>>,
    ) -> Result<R, StorageError> {
        let folders = self.folders(depth);
        self.with_folders(&folders, f)
    }

    fn folders(&self, depth: usize) -> Vec<DirKey, MAX_DEPTH> {
        self.path.iter().take(depth).map(|item| item.key).collect()
    }

    fn with_folders<R>(
        &mut self,
        folders: &[DirKey],
        f: impl FnOnce(
            &VolumeManager<Shared<D>, FixedTime>,
            RawDirectory,
        ) -> Result<R, embedded_sdmmc::Error<D::Error>>,
    ) -> Result<R, StorageError> {
        self.mount()?;
        let Volume::Fat(volume) = self.volume else {
            return Err(StorageError::Fs);
        };

        let result = (|| {
            let mut dir = self.vm.open_root_dir(volume)?;
            for key in folders {
                let DirKey::Fat(short) = key else {
                    let _ = self.vm.close_dir(dir);
                    return Err(embedded_sdmmc::Error::NotFound);
                };
                let child = self.vm.open_dir(dir, short);
                let _ = self.vm.close_dir(dir);
                dir = child?;
            }
            let r = f(&self.vm, dir);
            let _ = self.vm.close_dir(dir);
            r
        })();

        if let Err(embedded_sdmmc::Error::DeviceError(_)) = &result {
            // The card may have been removed. Reopen from the volume next time.
            self.volume = Volume::Unmounted;
            let _ = self.vm.close_volume(volume);
        }
        Ok(result?)
    }
}

fn exfat_entry(de: &DirectoryEntry, original: &str) -> Option<Entry> {
    if original.starts_with('.')
        || original.eq_ignore_ascii_case("System Volume Information")
        || original.eq_ignore_ascii_case("$RECYCLE.BIN")
        || de.valid_length != de.data_length
        || de.first_cluster < 2
    {
        return None;
    }
    let size = u32::try_from(de.valid_length).ok()?;
    let kind = entry_kind(de.is_directory, size)?;
    let name = display_name(original);
    Some(Entry {
        kind,
        name,
        short: None,
        size,
        read_only: false,
        id: EntryId::Exfat {
            first_cluster: de.first_cluster,
            contiguous: de.no_fat_chain,
        },
    })
}

/// Convert a directory entry to a listing entry. `None` for entries that are not shown.
fn to_entry(de: &DirEntry, long: Option<&str>) -> Option<Entry> {
    let attr = de.attributes;
    if attr.is_volume() || attr.is_hidden() || attr.is_system() {
        return None;
    }
    let base = de.name.base_name();
    if base == b"." || base == b".." {
        return None;
    }
    // Hide dot files (such as macOS "._xxx")
    if long.is_some_and(|n| n.starts_with('.')) {
        return None;
    }

    let kind = entry_kind(attr.is_directory(), de.size)?;
    let name = long.map(display_name).unwrap_or_else(|| {
        let mut name = String::new();
        let _ = write!(name, "{}", de.name);
        name
    });

    Some(Entry {
        kind,
        name,
        short: Some(de.name),
        size: de.size,
        read_only: attr.is_read_only(),
        id: EntryId::Fat {
            dir_block: de.entry_block.0,
            dir_offset: de.entry_offset,
        },
    })
}

fn entry_kind(directory: bool, size: u32) -> Option<EntryKind> {
    if directory {
        Some(EntryKind::Dir)
    } else if size == BLOCK as u32 {
        Some(EntryKind::BootSector)
    } else {
        geometry::detect(size)
            .filter(|f| f.supported)
            .map(EntryKind::Image)
    }
}

fn display_name(original: &str) -> String<NAME_LEN> {
    original
        .chars()
        .take(NAME_LEN)
        .map(|c| {
            if c.is_ascii() && !c.is_ascii_control() {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// Sort order: ".." -> folders -> files.
fn sort_key(e: &Entry) -> u8 {
    match e.kind {
        EntryKind::Parent => 0,
        EntryKind::Dir => 1,
        EntryKind::BootSector | EntryKind::Image(_) => 2,
    }
}

/// Name comparison (case-insensitive).
fn cmp_name(a: &Entry, b: &Entry) -> core::cmp::Ordering {
    let a = a.name.bytes().map(|c| c.to_ascii_lowercase());
    let b = b.name.bytes().map(|c| c.to_ascii_lowercase());
    a.cmp(b)
}

fn short_name_matches(short: &ShortFileName, name: &str) -> bool {
    let mut s: String<16> = String::new();
    let _ = write!(s, "{}", short);
    s.eq_ignore_ascii_case(name)
}

/// Use the SD card shared by the UI and USB for raw block reads/writes.
///
/// Both run on the same executor and never await while touching the SD card, so borrows never overlap.
impl<D: BlockDevice> RawBlocks for RefCell<Browser<D>>
where
    D::Error: core::error::Error,
{
    fn read_block(&self, lba: u32, buf: &mut [u8; BLOCK]) -> Result<(), DiskError> {
        let browser = self.try_borrow().map_err(|_| DiskError::Read)?;
        browser.device(|dev| {
            let mut block = [Block::new()];
            dev.read(&mut block, BlockIdx(lba)).map_err(|e| {
                log::warn!("SD read error (block {}): {:?}", lba, e);
                DiskError::Read
            })?;
            buf.copy_from_slice(&block[0].contents);
            Ok(())
        })
    }

    fn read_run(&self, lba: u32, blocks: &mut [Block]) -> Result<(), DiskError> {
        let browser = self.try_borrow().map_err(|_| DiskError::Read)?;
        browser.device(|dev| {
            dev.read(blocks, BlockIdx(lba)).map_err(|e| {
                log::warn!(
                    "SD cache read error (block {}, count {}): {:?}",
                    lba,
                    blocks.len(),
                    e
                );
                DiskError::Read
            })
        })
    }

    fn write_block(&self, lba: u32, buf: &[u8; BLOCK]) -> Result<(), DiskError> {
        let browser = self.try_borrow().map_err(|_| DiskError::Write)?;
        browser.device(|dev| {
            let mut block = [Block::new()];
            block[0].contents.copy_from_slice(buf);
            dev.write(&block, BlockIdx(lba)).map_err(|e| {
                log::warn!("SD write error (block {}): {:?}", lba, e);
                DiskError::Write
            })
        })
    }
}
