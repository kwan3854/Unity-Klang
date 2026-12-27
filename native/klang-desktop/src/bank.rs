//! Bounded reads from a file, archive or an immutable memory loan.
use std::io::{ErrorKind::InvalidInput, Read, Seek, SeekFrom};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering::Relaxed},
};

/// An alternate seekable backing store for archives and I/O stress tests.
pub trait Reader: Read + Seek + Send {}
impl<T: Read + Seek + Send> Reader for T {}
pub trait Provider: std::fmt::Debug + Send + Sync {
    fn open(&self) -> std::io::Result<Box<dyn Reader>>;
}

/// The owner of an immutable byte slice remains alive throughout decoding.
#[derive(Debug)]
pub enum Bank<'a> {
    Memory(&'a [u8]),
    Provider(&'a dyn Provider),
    File(&'a str, u64, u64),
}
pub trait Backing {
    fn bank(&self) -> Bank<'_>;
}

/// A slice of one file or borrowed asset. No decoder can read through a bank
/// boundary. File reads, including seek-index reads, are counted here.
pub struct Source<T> {
    asset: Arc<T>,
    file: Option<Box<dyn Reader>>,
    pos: u64,
    len: u64,
    counter: Arc<AtomicU64>,
}
impl<T> std::fmt::Debug for Source<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Source")
            .field("pos", &self.pos)
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}
impl<T: Backing> Source<T> {
    pub fn open(asset: &Arc<T>, counter: &Arc<AtomicU64>) -> std::io::Result<Self> {
        let (file, len) = match asset.bank() {
            Bank::File(path, start, length) => {
                let mut file = std::fs::File::open(path)?;
                let available = file
                    .metadata()?
                    .len()
                    .checked_sub(start)
                    .ok_or(InvalidInput)?;
                if length > available {
                    return Err(InvalidInput.into());
                }
                file.seek(SeekFrom::Start(start))?;
                (
                    Some(Box::new(file) as Box<dyn Reader>),
                    if length == 0 { available } else { length },
                )
            }
            Bank::Provider(p) => {
                let mut file = p.open()?;
                let len = file.seek(SeekFrom::End(0))?;
                file.rewind()?;
                (Some(file), len)
            }
            Bank::Memory(data) => (None, data.len() as u64),
        };
        Ok(Self {
            asset: asset.clone(),
            file,
            len,
            pos: 0,
            counter: counter.clone(),
        })
    }
}
impl<T: Backing> Read for Source<T> {
    fn read(&mut self, dst: &mut [u8]) -> std::io::Result<usize> {
        let n = (self.len - self.pos).min(dst.len() as u64) as usize;
        let n = if let Some(file) = &mut self.file {
            file.read(&mut dst[..n])?
        } else {
            let Bank::Memory(data) = self.asset.bank() else {
                return Err(InvalidInput.into());
            };
            dst[..n].copy_from_slice(
                data.get(self.pos as usize..)
                    .and_then(|x| x.get(..n))
                    .ok_or(InvalidInput)?,
            );
            n
        };
        self.pos += n as u64;
        self.counter.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}
impl<T: Backing> Seek for Source<T> {
    fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
        let pos = match from {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
        }
        .filter(|&p| p <= self.len)
        .ok_or(std::io::ErrorKind::InvalidInput)?;
        if let (Some(file), Bank::File(_, start, _)) = (&mut self.file, self.asset.bank()) {
            file.seek(SeekFrom::Start(start.checked_add(pos).ok_or(InvalidInput)?))?;
        }
        if let (Some(file), Bank::Provider(_)) = (&mut self.file, self.asset.bank()) {
            file.seek(SeekFrom::Start(pos))?;
        }
        self.pos = pos;
        Ok(pos)
    }
}
