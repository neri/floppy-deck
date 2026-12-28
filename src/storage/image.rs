//! Present an image file on the SD card as a USB "floppy disk".
//!
//! On insert, the image's physical layout (a list of [`fat::Extent`]) is computed, and normal writes go directly
//! to SD physical blocks (write-through). The file size never changes, so the FAT is not rewritten.

use embedded_sdmmc::Block;
use heapless::{String, Vec};

use super::browser::{Entry, EntryKind, NAME_LEN};
use super::fat::{self, BLOCK, BlockReader, Extent, FatError, MAX_EXTENTS};
use super::geometry::{FORMATS, Geometry};
use super::{Disk, DiskError};

/// Raw SD block reads/writes.
pub trait RawBlocks {
    fn read_block(&self, lba: u32, buf: &mut [u8; BLOCK]) -> Result<(), DiskError>;
    fn read_run(&self, lba: u32, blocks: &mut [Block]) -> Result<(), DiskError>;
    fn write_block(&self, lba: u32, buf: &[u8; BLOCK]) -> Result<(), DiskError>;
}

/// Position of an entry in a directory. Used to identify the inserted image in the listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryId {
    pub dir_block: u32,
    pub dir_offset: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MountError {
    /// File that cannot be inserted (folder, unsupported size, etc.).
    NotMountable,
    InvalidSignature,
    /// SD read failed.
    Io,
    /// Unexpected file system or cluster chain.
    Fat(FatError),
}

// The sector fits in the space otherwise reserved for the extent list.
enum Backing {
    Raw(Vec<Extent, MAX_EXTENTS>),
    BootSector([u8; BLOCK]),
}

/// The inserted image.
pub struct MountedImage {
    pub name: String<NAME_LEN>,
    pub id: EntryId,
    pub geometry: Geometry,
    /// Fixed protection from the file attribute or the image type.
    pub read_only: bool,
    backing: Backing,
}

impl MountedImage {
    pub fn is_boot_sector(&self) -> bool {
        matches!(self.backing, Backing::BootSector(_))
    }

    /// Whether it is physically contiguous (not fragmented).
    pub fn is_contiguous(&self) -> bool {
        self.extent_count() <= 1
    }

    pub fn extent_count(&self) -> usize {
        match &self.backing {
            Backing::Raw(extents) => extents.len(),
            Backing::BootSector(_) => 1,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum RamMode {
    #[default]
    Off,
    Clean,
    Dirty,
}

pub struct ImageDisk<R: RawBlocks + 'static> {
    sd: &'static R,
    mounted: Option<MountedImage>,
    cache: &'static mut [Block],
    // Only this prefix belongs to the current medium. The rest may contain
    // bytes from a previous disk until the background fill reaches it.
    cached_blocks: usize,
    cache_target: usize,
    ram: RamMode,
    #[cfg(feature = "dev-cdc")]
    bypass: bool,
    /// Incremented on every insert/eject. The USB side uses this to detect media changes.
    generation: u32,
    /// Write-protect switch (a drive-side setting; kept across reinsertion).
    wp_switch: bool,
    /// An SD error occurred during read/write (the UI ejects and shows the error).
    io_error: bool,
}

impl<R: RawBlocks + 'static> ImageDisk<R> {
    pub const fn new(sd: &'static R) -> Self {
        Self {
            sd,
            mounted: None,
            cache: &mut [],
            cached_blocks: 0,
            cache_target: 0,
            ram: RamMode::Off,
            #[cfg(feature = "dev-cdc")]
            bypass: false,
            generation: 0,
            wp_switch: false,
            io_error: false,
        }
    }

    pub fn with_cache(mut self, cache: &'static mut [Block]) -> Self {
        self.cache = cache;
        self.clear_cache();
        self
    }

    #[cfg(feature = "dev-cdc")]
    pub fn bypass_cache(&mut self, bypass: bool) -> bool {
        if self.ram != RamMode::Off {
            return true;
        }
        self.bypass = bypass;
        self.cached_blocks != 0 && !bypass
    }

    /// Return true if an SD error occurred, and clear the record.
    pub fn take_io_error(&mut self) -> bool {
        core::mem::take(&mut self.io_error)
    }

    /// Read the first block of a file that is not inserted (for the info display).
    ///
    /// Bypasses embedded-sdmmc's block cache, so the latest contents can be read even right after
    /// being rewritten over USB.
    pub fn read_file_head(&self, id: EntryId, buf: &mut [u8; BLOCK]) -> Result<(), MountError> {
        let reader = Reader(self.sd);
        let mut dir = [0u8; BLOCK];
        reader.read_block(id.dir_block, &mut dir).map_err(|_| MountError::Io)?;
        let o = id.dir_offset as usize;
        let raw = dir.get(o..o + 32).ok_or(MountError::Fat(FatError::BrokenChain))?;
        let cluster = fat::first_cluster(raw);
        let layout = fat::read_layout(&reader).map_err(MountError::Fat)?;
        if cluster < 2 || cluster >= layout.cluster_count + 2 {
            return Err(MountError::Fat(FatError::BrokenChain));
        }
        let block = layout.data_start + (cluster - 2) * layout.sectors_per_cluster;
        reader.read_block(block, buf).map_err(|_| MountError::Io)
    }

    pub fn mounted(&self) -> Option<&MountedImage> {
        self.mounted.as_ref()
    }

    pub fn ram_mode(&self) -> RamMode {
        self.ram
    }

    fn cache_ready(&self) -> bool {
        self.cache_target != 0 && self.cached_blocks == self.cache_target
    }

    pub fn can_enter_ram(&self) -> bool {
        // Fixed RO media never need a writable cache. The next disk will
        // stay protected until it has been fully loaded.
        !self.cache.is_empty()
            && (self.mounted.as_ref().is_none_or(|m| m.read_only) || self.cache_ready())
    }

    /// Apply both saved switches as a single media change. The caller
    /// confirms any discard and waits for in-flight USB transfers first.
    pub fn apply_switches(&mut self, ram: bool, wp: bool) {
        let was_ram = self.ram != RamMode::Off;
        if was_ram == ram && self.wp_switch == wp {
            return;
        }
        if !ram {
            if self.ram == RamMode::Dirty {
                self.cached_blocks = 0;
            }
            self.ram = RamMode::Off;
        } else if !was_ram {
            self.ram = RamMode::Clean;
        }
        self.wp_switch = wp;
        if self.mounted.is_some() {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Whether it is actually write-protected (switch or fixed protection).
    pub fn is_write_protected(&self) -> bool {
        let protected = if self.ram == RamMode::Off {
            self.wp_switch
        } else {
            !self.cache_ready()
        };
        protected || self.mounted.as_ref().is_some_and(|m| m.read_only)
    }

    /// Insert an entry from the listing. Replaces any currently inserted image.
    pub fn mount(&mut self, entry: &Entry, id: EntryId) -> Result<(), MountError> {
        let (geometry, backing, count) = match entry.kind {
            EntryKind::BootSector if entry.size == BLOCK as u32 => {
                let mut sector = [0; BLOCK];
                self.read_file_head(id, &mut sector)?;
                if sector[510..] != [0x55, 0xaa] {
                    return Err(MountError::InvalidSignature);
                }
                (FORMATS[0].geometry, Backing::BootSector(sector), 0)
            }
            EntryKind::Image(Some(format))
                if format.supported && entry.size == format.geometry.total_bytes() =>
            {
                let extents = self.raw_extents(id, entry.size)?;
                (format.geometry, Backing::Raw(extents), entry.size as usize / BLOCK)
            }
            _ => return Err(MountError::NotMountable),
        };
        self.clear_cache();
        self.cache_target = if count <= self.cache.len() { count } else { 0 };
        self.mounted = Some(MountedImage {
            name: entry.name.clone(),
            id,
            geometry,
            read_only: entry.read_only || matches!(backing, Backing::BootSector(_)),
            backing,
        });
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    fn raw_extents(&self, id: EntryId, size: u32) -> Result<Vec<Extent, MAX_EXTENTS>, MountError> {
        // Read the directory entry directly to get the starting cluster
        let reader = Reader(self.sd);
        let mut dir = [0u8; BLOCK];
        reader.read_block(id.dir_block, &mut dir).map_err(|_| MountError::Io)?;
        let o = id.dir_offset as usize;
        let raw = dir.get(o..o + 32).ok_or(MountError::Fat(FatError::BrokenChain))?;
        let cluster = fat::first_cluster(raw);

        let layout = fat::read_layout(&reader).map_err(MountError::Fat)?;
        fat::file_extents(&reader, &layout, cluster, size).map_err(MountError::Fat)
    }

    fn clear_cache(&mut self) {
        // Discard only the previous medium's changes, keeping the drive mode.
        if self.ram == RamMode::Dirty {
            self.ram = RamMode::Clean;
        }
        self.cached_blocks = 0;
        self.cache_target = 0;
    }

    pub fn loading_percent(&self) -> Option<u32> {
        (self.cached_blocks < self.cache_target)
            .then(|| (self.cached_blocks * 100 / self.cache_target) as u32)
    }

    /// Run at most one SD multi-block transaction before yielding to USB.
    pub fn fill_step(&mut self) -> Result<(), DiskError> {
        if self.cached_blocks >= self.cache_target {
            return Ok(());
        }
        let m = self.mounted.as_ref().ok_or(DiskError::NoMedium)?;
        let mut offset = self.cached_blocks;
        let Backing::Raw(extents) = &m.backing else {
            return Err(DiskError::Read);
        };
        for extent in extents {
            if offset >= extent.blocks as usize {
                offset -= extent.blocks as usize;
                continue;
            }
            let n = (extent.blocks as usize - offset)
                .min(32)
                .min(self.cache_target - self.cached_blocks);
            let end = self.cached_blocks + n;
            self.sd.read_run(
                extent.first_block + offset as u32,
                &mut self.cache[self.cached_blocks..end],
            )?;
            self.cached_blocks = end;
            if self.ram != RamMode::Off && self.cache_ready() && !m.read_only {
                // The host may have seen write protection during the fill.
                self.generation = self.generation.wrapping_add(1);
            }
            return Ok(());
        }
        Err(DiskError::Read)
    }

    /// Eject.
    pub fn eject(&mut self) {
        self.clear_cache();
        if self.mounted.take().is_some() {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// Physical location of the `k`-th block (512-byte units) of image sector `lba`.
    fn physical(&self, lba: u32, k: u32) -> Result<(u32, &MountedImage), DiskError> {
        let m = self.mounted.as_ref().ok_or(DiskError::NoMedium)?;
        let per_sector = u32::from(m.geometry.bytes_per_sector) / BLOCK as u32;
        if lba >= m.geometry.total_sectors() {
            return Err(DiskError::Read);
        }
        let Backing::Raw(extents) = &m.backing else {
            return Err(DiskError::Read);
        };
        let block = fat::map_block(extents, lba * per_sector + k).ok_or(DiskError::Read)?;
        Ok((block, m))
    }
}

impl<R: RawBlocks + 'static> Disk for ImageDisk<R> {
    fn geometry(&self) -> Option<Geometry> {
        self.mounted.as_ref().map(|m| m.geometry)
    }

    fn write_protected(&self) -> bool {
        self.is_write_protected()
    }

    fn media_generation(&self) -> u32 {
        self.generation
    }

    fn read(&mut self, lba: u32, buf: &mut [u8]) -> Result<(), DiskError> {
        let m = self.mounted.as_ref().ok_or(DiskError::NoMedium)?;
        if lba >= m.geometry.total_sectors() || buf.len() != usize::from(m.geometry.bytes_per_sector) {
            return Err(DiskError::Read);
        }
        if let Backing::BootSector(sector) = &m.backing {
            if lba == 0 {
                buf.copy_from_slice(sector);
            } else {
                buf.fill(0);
            }
            return Ok(());
        }
        let blocks = buf.len() / BLOCK;
        let first = lba as usize * blocks;
        let cached = first + blocks <= self.cached_blocks;
        #[cfg(feature = "dev-cdc")]
        let cached = cached && (!self.bypass || self.ram != RamMode::Off);
        if cached {
            for (dst, src) in buf.chunks_exact_mut(BLOCK).zip(&self.cache[first..]) {
                dst.copy_from_slice(&src.contents);
            }
            return Ok(());
        }
        let blocks = u32::from(m.geometry.bytes_per_sector) / BLOCK as u32;
        for k in 0..blocks {
            let (phys, _) = self.physical(lba, k)?;
            let chunk: &mut [u8; BLOCK] = (&mut buf[k as usize * BLOCK..(k as usize + 1) * BLOCK])
                .try_into()
                .map_err(|_| DiskError::Read)?;
            if let Err(e) = self.sd.read_block(phys, chunk) {
                self.io_error = true;
                return Err(e);
            }
        }
        Ok(())
    }

    fn write(&mut self, lba: u32, buf: &[u8]) -> Result<(), DiskError> {
        if self.is_write_protected() {
            return Err(DiskError::Write);
        }
        if self.ram != RamMode::Off {
            let geometry = self.geometry().ok_or(DiskError::NoMedium)?;
            if lba >= geometry.total_sectors()
                || buf.len() != usize::from(geometry.bytes_per_sector)
            {
                return Err(DiskError::Write);
            }
            let blocks = buf.len() / BLOCK;
            let first = lba as usize * blocks;
            let dst = self.cache[..self.cached_blocks]
                .get_mut(first..first + blocks)
                .ok_or(DiskError::Write)?;
            for (block, src) in dst.iter_mut().zip(buf.chunks_exact(BLOCK)) {
                block.contents.copy_from_slice(src);
            }
            self.ram = RamMode::Dirty;
            return Ok(());
        }
        let (_, m) = self.physical(lba, 0)?;
        let blocks = u32::from(m.geometry.bytes_per_sector) / BLOCK as u32;
        for k in 0..blocks {
            let (phys, _) = self.physical(lba, k)?;
            let chunk: &[u8; BLOCK] = (&buf[k as usize * BLOCK..(k as usize + 1) * BLOCK])
                .try_into()
                .map_err(|_| DiskError::Write)?;
            if let Err(e) = self.sd.write_block(phys, chunk) {
                self.io_error = true;
                self.clear_cache();
                return Err(e);
            }
            let index = (lba * blocks + k) as usize;
            if index < self.cached_blocks {
                self.cache[index].contents.copy_from_slice(chunk);
            }
        }
        Ok(())
    }
}

/// Use [`RawBlocks`] as a [`BlockReader`] for FAT parsing.
struct Reader<'a, R: RawBlocks>(&'a R);

impl<R: RawBlocks> BlockReader for Reader<'_, R> {
    fn read_block(&self, lba: u32, buf: &mut [u8; BLOCK]) -> Result<(), FatError> {
        self.0.read_block(lba, buf).map_err(|_| FatError::Io)
    }
}
