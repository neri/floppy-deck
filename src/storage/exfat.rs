//! Read-only exFAT metadata access. Only the fixed-size config payload is written here.
use embedded_sdmmc::{Block, BlockCount, BlockDevice, BlockIdx};
use exfat_embedded::{Directory, DirectoryEntry, FileSystem, Scratch, Workspace};
use heapless::String;

use super::browser::StorageError::{self, Fs, NoCard};
use super::fat::{self, BLOCK, BlockReader, FatError, FatKind};
use crate::config::{MAX_LEN, MAX_LFN_BYTES};

pub(super) struct Shared<D: 'static>(pub &'static D);

impl<D: BlockDevice> BlockDevice for Shared<D> {
    type Error = D::Error;
    fn read(&self, blocks: &mut [Block], start: BlockIdx) -> Result<(), D::Error> {
        self.0.read(blocks, start)
    }
    fn write(&self, blocks: &[Block], start: BlockIdx) -> Result<(), D::Error> {
        self.0.write(blocks, start)
    }
    fn num_blocks(&self) -> Result<BlockCount, D::Error> {
        self.0.num_blocks()
    }
}

impl<D: BlockDevice> BlockReader for Shared<D> {
    fn read_block(&self, lba: u32, buf: &mut [u8; BLOCK]) -> Result<(), FatError> {
        let mut block = Block::new();
        self.read(core::slice::from_mut(&mut block), BlockIdx(lba))
            .map_err(|_| FatError::Io)?;
        *buf = block.contents;
        Ok(())
    }
}

struct ReadOnly<D: 'static> {
    card: Shared<D>,
    count: u64,
}

impl<D: BlockDevice> exfat_embedded::BlockDevice for ReadOnly<D> {
    type Error = StorageError;
    fn sector_size(&self) -> usize {
        BLOCK
    }
    fn sector_count(&self) -> u64 {
        self.count
    }
    fn read_sector(&mut self, lba: u64, out: &mut [u8]) -> Result<(), StorageError> {
        if lba >= self.count {
            return Err(Fs);
        }
        self.card
            .read_block(lba as u32, out.try_into().map_err(|_| Fs)?)
            .map_err(|_| NoCard)
    }
    fn write_sector(&mut self, _: u64, _: &[u8]) -> Result<(), StorageError> {
        Err(Fs)
    }
    fn flush(&mut self) -> Result<(), StorageError> {
        Ok(())
    }
}

impl From<exfat_embedded::Error<StorageError>> for StorageError {
    fn from(e: exfat_embedded::Error<StorageError>) -> Self {
        log::warn!("exFAT: {:?}", e);
        match e {
            exfat_embedded::Error::Device(err) => err,
            _ => Fs,
        }
    }
}

pub(super) struct Exfat<D: 'static> {
    fs: FileSystem<ReadOnly<D>>,
    scratch: [u8; BLOCK],
    workspace: Workspace,
}

impl<D: BlockDevice> Exfat<D> {
    pub fn probe(card: &'static D) -> Result<Option<Self>, StorageError> {
        let card = Shared(card);
        let mut scratch = [0; BLOCK];
        card.read_block(0, &mut scratch).map_err(|_| NoCard)?;
        if scratch[450] != 7 {
            return Ok(None);
        }
        if scratch[446..510].chunks_exact(16).any(|e| e[4] == 0xee) {
            return Err(Fs);
        }
        fat::read_layout(&card).map_err(|_| Fs)?;
        let count = u64::from(card.num_blocks().map_err(|_| NoCard)?.0);
        let fs = FileSystem::mount(ReadOnly { card, count }, &mut Scratch::new(&mut scratch))?;
        Ok(Some(Self {
            fs,
            scratch,
            workspace: Workspace::new(),
        }))
    }

    pub fn visit(
        &mut self,
        dir: Option<Directory>,
        mut visit: impl FnMut(&DirectoryEntry, &str) -> bool,
    ) -> Result<(), StorageError> {
        let mut scratch = Scratch::new(&mut self.scratch);
        let visitor = |de: &DirectoryEntry| {
            let mut name = String::<MAX_LFN_BYTES>::new();
            for c in char::decode_utf16(de.name_utf16().iter().copied()) {
                let Ok(c) = c else { return true };
                if name.push(c).is_err() {
                    return true;
                }
            }
            visit(de, &name)
        };
        match dir {
            Some(dir) => self.fs.read_directory(dir, &mut scratch, visitor)?,
            None => self.fs.read_root(&mut scratch, visitor)?,
        }
        Ok(())
    }

    pub fn read_config(&mut self, name: &str, buf: &mut [u8]) -> Result<usize, StorageError> {
        let mut scratch = Scratch::new(&mut self.scratch);
        let mut file = self
            .fs
            .open_with_workspace(name, &mut scratch, &mut self.workspace)?;
        Ok(self.fs.read(&mut file, buf, &mut scratch)?)
    }

    pub fn save_config(&mut self, name: &str, data: &[u8]) -> Result<(), StorageError> {
        let de = self
            .fs
            .lookup_with_workspace(
                name,
                &mut Scratch::new(&mut self.scratch),
                &mut self.workspace,
            )
            .map_err(|e| match e {
                exfat_embedded::Error::PathNotFound => StorageError::ConfigUnavailable,
                other => other.into(),
            })?;
        if de.is_directory
            || de.valid_length != de.data_length
            || de.data_length >= MAX_LEN as u64
            || de.data_length < data.len() as u64
        {
            return Err(StorageError::ConfigUnavailable);
        }
        let size = de.data_length as usize;
        let card = &self.fs.device().card;
        let layout = fat::read_layout(card).map_err(|_| Fs)?;
        if layout.kind != FatKind::Exfat {
            return Err(Fs);
        }
        let extents = fat::file_extents(
            card,
            &layout,
            de.first_cluster,
            size as u32,
            de.no_fat_chain,
        )
        .map_err(|_| Fs)?;
        for start in (0..size).step_by(BLOCK) {
            let lba = fat::map_block(&extents, (start / BLOCK) as u32).ok_or(Fs)?;
            let mut block = Block::new();
            let len = (size - start).min(BLOCK);
            if len < BLOCK {
                card.read_block(lba, &mut block.contents)
                    .map_err(|_| NoCard)?;
            }
            let bytes = &mut block.contents[..len];
            bytes.fill(b' ');
            let n = data.len().saturating_sub(start).min(len);
            if n > 0 {
                bytes[..n].copy_from_slice(&data[start..start + n]);
            }
            if start + n == data.len() && n < len {
                bytes[n] = b'#';
            }
            card.write(&[block], BlockIdx(lba)).map_err(|_| NoCard)?;
        }
        Ok(())
    }
}
