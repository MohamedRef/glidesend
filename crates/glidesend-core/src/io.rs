//! Pipelined file I/O for transfers.
//!
//! * [`read_ahead_stream`] reads a source on a blocking thread in large chunks and hands them to
//!   the async side through a small bounded queue, so disk reads overlap TLS encryption and
//!   network writes instead of alternating with them.
//! * [`FileWriter`] does the reverse on the receiving side: network chunks are queued without
//!   copying and written by a blocking thread with vectored writes, so disk writes overlap
//!   TLS decryption and the async runtime never blocks on the filesystem.

use bytes::Bytes;
use futures_util::Stream;
use std::io::{self, IoSlice, Read, Write};
use std::path::PathBuf;
#[cfg(any(unix, windows))]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

/// Whether two files hold the same bytes from where they are on. Stops at the first difference.
pub fn same_bytes(mut a: &std::fs::File, mut b: &std::fs::File) -> io::Result<bool> {
    const CHUNK: usize = 1024 * 1024;
    let (mut left, mut right) = (vec![0u8; CHUNK], vec![0u8; CHUNK]);
    loop {
        let read = match a.read(&mut left) {
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if read == 0 {
            return Ok(b.read(&mut right[..1])? == 0);
        }
        match b.read_exact(&mut right[..read]) {
            Ok(()) if left[..read] == right[..read] => {}
            Ok(()) => return Ok(false),
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(err) => return Err(err),
        }
    }
}

/// Where a read-ahead stream gets its bytes from.
pub enum ReadSource {
    /// An already opened file, read sequentially from its current position.
    File(std::fs::File),
    /// A file read with positional reads (`pread`), so several readers can share one descriptor.
    #[cfg(unix)]
    Positional(Arc<std::fs::File>),
}

/// What a file looked like when a send began. It changes when an app saves the file again, and
/// the bytes read before and after no longer belong together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileState {
    size: u64,
    modified_ms: Option<u128>,
}

impl FileState {
    /// `None` for what has no fixed content to compare: a pipe, a device.
    pub(crate) fn of(meta: &std::fs::Metadata) -> Option<Self> {
        let modified = meta.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
        meta.is_file().then(|| Self { size: meta.len(), modified_ms: modified.map(|d| d.as_millis()) })
    }

    fn check(self, file: &std::fs::File) -> io::Result<()> {
        if Self::of(&file.metadata()?) == Some(self) {
            return Ok(());
        }
        Err(io::Error::other("the file changed while it was being sent"))
    }
}

/// Reads `len` bytes of `source`, starting at byte `start`, in chunks of `chunk` bytes on a
/// blocking thread, keeping up to `depth` chunks queued ahead of the consumer. Dropping the
/// stream stops the reader.
///
/// The stream yields exactly `len` bytes or ends with an error (`UnexpectedEof` if the source
/// is shorter than `start + len`), so it always matches the size announced to the receiver.
/// With `expected`, a source that no longer looks like that fails before its last chunk is
/// handed over, so the receiver never takes a mix of an old and a new file for a whole one.
pub fn read_ahead_stream(
    source: ReadSource,
    start: u64,
    len: u64,
    chunk: usize,
    depth: usize,
    expected: Option<FileState>,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    let chunk = chunk.max(16 * 1024);
    let (tx, rx) = mpsc::channel::<io::Result<Bytes>>(depth.max(1));

    tokio::task::spawn_blocking(move || {
        let mut reader = match source {
            ReadSource::File(mut f) => {
                if start > 0 {
                    use std::io::{Seek, SeekFrom};
                    if let Err(e) = f.seek(SeekFrom::Start(start)) {
                        let _ = tx.blocking_send(Err(e));
                        return;
                    }
                }
                OpenedSource::Sequential(f)
            }
            #[cfg(unix)]
            ReadSource::Positional(f) => OpenedSource::Positional(f),
        };
        let unchanged = |reader: &OpenedSource| expected.map_or(Ok(()), |state| state.check(reader.file()));
        if let Err(e) = unchanged(&reader) {
            let _ = tx.blocking_send(Err(e));
            return;
        }
        let mut pos: u64 = 0;
        while pos < len {
            let want = (len - pos).min(chunk as u64) as usize;
            let mut buf = vec![0u8; want];
            match reader.fill(&mut buf, start + pos) {
                Ok(n) if n == want => {}
                Ok(_) => {
                    let _ = tx.blocking_send(Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "source is shorter than its announced size",
                    )));
                    return;
                }
                Err(e) => {
                    let _ = tx.blocking_send(Err(e));
                    return;
                }
            }
            pos += want as u64;
            if pos == len {
                if let Err(e) = unchanged(&reader) {
                    let _ = tx.blocking_send(Err(e));
                    return;
                }
            }
            if tx.blocking_send(Ok(Bytes::from(buf))).is_err() {
                return; // consumer dropped: transfer cancelled or finished early
            }
        }
    });

    futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) })
}

enum OpenedSource {
    Sequential(std::fs::File),
    #[cfg(unix)]
    Positional(Arc<std::fs::File>),
}

impl OpenedSource {
    fn file(&self) -> &std::fs::File {
        match self {
            Self::Sequential(f) => f,
            #[cfg(unix)]
            Self::Positional(f) => f,
        }
    }

    /// Fills `buf` starting at file offset `pos`; returns fewer bytes only at end of file.
    fn fill(&mut self, buf: &mut [u8], _pos: u64) -> io::Result<usize> {
        let mut filled = 0;
        while filled < buf.len() {
            let n = match self {
                Self::Sequential(f) => f.read(&mut buf[filled..]),
                #[cfg(unix)]
                Self::Positional(f) => {
                    use std::os::unix::fs::FileExt;
                    f.read_at(&mut buf[filled..], _pos + filled as u64)
                }
            };
            match n {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.raw_os_error() == Some(29) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "source is not seekable (ESPIPE)",
                    ));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(filled)
    }
}

/// Upper bound of bytes handed to one `write_vectored` call.
const WRITE_BATCH_BYTES: usize = 4 * 1024 * 1024;
/// Upper bound of slices handed to one `write_vectored` call (below every platform's IOV_MAX).
const WRITE_BATCH_SLICES: usize = 256;
/// Bytes written to a file before they are flushed to the drive: a slow one (a USB stick) then
/// holds the sender back as it goes, instead of keeping its last answer waiting for minutes.
const FLUSH_EVERY: u64 = 64 * 1024 * 1024;

/// A file being written by a blocking thread. Chunks are queued without copying.
pub struct FileWriter {
    tx: Option<mpsc::Sender<Bytes>>,
    handle: Option<tokio::task::JoinHandle<io::Result<Arc<std::fs::File>>>>,
}

impl FileWriter {
    /// Creates `path` in `folder` (with the folders above it) on a blocking thread and starts
    /// writing. `queue_chunks` bounds how many network chunks may wait for the disk.
    pub fn create(folder: crate::folder::Folder, path: PathBuf, queue_chunks: usize) -> Self {
        let (tx, mut rx) = mpsc::channel::<Bytes>(queue_chunks.max(1));
        let handle = tokio::task::spawn_blocking(move || -> io::Result<Arc<std::fs::File>> {
            let mut file = folder.create(&path)?;
            let mut unflushed = 0;
            let mut batch: Vec<Bytes> = Vec::with_capacity(WRITE_BATCH_SLICES);
            while let Some(first) = rx.blocking_recv() {
                let mut batch_bytes = first.len();
                batch.push(first);
                while batch.len() < WRITE_BATCH_SLICES && batch_bytes < WRITE_BATCH_BYTES {
                    match rx.try_recv() {
                        Ok(next) => {
                            batch_bytes += next.len();
                            batch.push(next);
                        }
                        Err(_) => break,
                    }
                }
                write_all_vectored(&mut file, &batch)?;
                batch.clear();
                unflushed += batch_bytes as u64;
                if unflushed >= FLUSH_EVERY {
                    flush_to_drive(&file)?;
                    unflushed = 0;
                }
            }
            file.flush()?;
            Ok(Arc::new(file))
        });
        Self { tx: Some(tx), handle: Some(handle) }
    }

    /// Queues one chunk. Fails if the writer thread stopped (disk error).
    pub async fn write(&mut self, chunk: Bytes) -> io::Result<()> {
        let Some(tx) = &self.tx else {
            return Err(io::Error::other("writer already stopped"));
        };
        if tx.send(chunk).await.is_err() {
            self.tx = None;
            return Err(self.join().await.err().unwrap_or_else(|| io::Error::other("writer stopped")));
        }
        Ok(())
    }

    /// Writes into an already open file at `offset` and onwards with positional writes
    /// so several writers can fill different parts of one file at the same time.
    /// `written` counts the bytes on disk, from `offset` on, as each write completes.
    #[cfg(any(unix, windows))]
    pub fn create_at(
        file: Arc<std::fs::File>,
        offset: u64,
        queue_chunks: usize,
        written: Arc<AtomicU64>,
    ) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::FileExt;
        let (tx, mut rx) = mpsc::channel::<Bytes>(queue_chunks.max(1));
        let handle = tokio::task::spawn_blocking(move || -> io::Result<Arc<std::fs::File>> {
            let mut pos = offset;
            while let Some(chunk) = rx.blocking_recv() {
                #[cfg(unix)]
                file.write_all_at(&chunk, pos)?;
                #[cfg(windows)]
                write_all_at(&file, &chunk, pos)?;
                pos += chunk.len() as u64;
                written.fetch_add(chunk.len() as u64, Ordering::Release);
            }
            Ok(file)
        });
        Self { tx: Some(tx), handle: Some(handle) }
    }

    /// Waits until every queued chunk has reached the drive. The drive may fail or turn out full
    /// only then: the system takes the bytes into memory first.
    pub async fn finish(self) -> io::Result<()> {
        let file = self.finish_unflushed().await?;
        match tokio::task::spawn_blocking(move || flush_to_drive(&file)).await {
            Ok(flushed) => flushed,
            Err(e) => Err(io::Error::other(e.to_string())),
        }
    }

    /// Waits until the system has taken every queued chunk. The bytes are safe only after
    /// [`flush_to_drive`] on the file returned.
    pub async fn finish_unflushed(mut self) -> io::Result<Arc<std::fs::File>> {
        self.tx = None;
        self.join().await
    }

    /// Stops writing and waits for the thread to exit, so the caller can safely delete the file
    /// (the thread can no longer create or write it afterwards).
    pub async fn abort(mut self) {
        self.tx = None;
        let _ = self.join().await;
    }

    async fn join(&mut self) -> io::Result<Arc<std::fs::File>> {
        let Some(handle) = self.handle.take() else {
            return Err(io::Error::other("writer already stopped"));
        };
        match handle.await {
            Ok(res) => res,
            Err(e) => Err(io::Error::other(e.to_string())),
        }
    }
}

/// Blocks until what was written to `file` (or, for a folder, the names in it) has reached the
/// drive. A place that knows no flushing (some network drives) is no failure.
pub fn flush_to_drive(file: &std::fs::File) -> io::Result<()> {
    // On a Mac this also empties the drive's own memory, which network drives refuse to do.
    #[cfg(target_vendor = "apple")]
    let flushed = file.sync_data().or_else(|_| flush_to_system(file));
    #[cfg(not(target_vendor = "apple"))]
    let flushed = file.sync_data();
    flushed.or_else(|err| match err.kind() {
        io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput => Ok(()),
        _ => Err(err),
    })
}

/// Blocks until the bytes of these small files of one folder have reached the drive, sooner
/// than one flush after the other. On a Mac they may still be in the drive's own memory, as
/// emptying that for each of them takes long: a [`flush_to_drive`] after the last does it for all.
pub fn flush_many(files: &[Arc<std::fs::File>]) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    if let Some(all) = files.first().and_then(|file| flush_file_system(file)) {
        return all;
    }
    std::thread::scope(|threads| {
        let flushing: Vec<_> = files
            .chunks(files.len().div_ceil(8).max(1))
            .map(|some| threads.spawn(move || some.iter().try_for_each(|file| flush_small(file))))
            .collect();
        let died = |_| Err(io::Error::other("flushing stopped"));
        flushing.into_iter().map(|t| t.join().unwrap_or_else(died)).fold(Ok(()), io::Result::and)
    })
}

fn flush_small(file: &std::fs::File) -> io::Result<()> {
    #[cfg(target_vendor = "apple")]
    return flush_to_system(file);
    #[cfg(not(target_vendor = "apple"))]
    flush_to_drive(file)
}

/// Flushes everything on `file`'s drive in one go, much quicker than file by file on a hard disk
/// or a USB stick. `None` where the system does not promise that this reaches the drive: a
/// network drive, or one served by another program (FUSE), and while another app writes much,
/// as that would be waited for too.
#[cfg(target_os = "linux")]
fn flush_file_system(file: &std::fs::File) -> Option<io::Result<()>> {
    use std::os::fd::AsRawFd;
    const MUCH_KB: u64 = 512 * 1024;
    let memory = std::fs::read_to_string("/proc/meminfo").ok()?;
    let unwritten = memory.lines().find_map(|line| line.strip_prefix("Dirty:"))?;
    if unwritten.trim().trim_end_matches(" kB").parse::<u64>().ok()? > MUCH_KB {
        return None;
    }
    // ext2 to ext4, btrfs, xfs, f2fs, FAT, exFAT and tmpfs.
    const LOCAL: [u32; 7] = [0xEF53, 0x9123_683E, 0x5846_5342, 0xF2F5_2010, 0x4D44, 0x2011_BAB0, 0x0102_1994];
    // SAFETY: statfs is plain data; the descriptor is open and `fs` is writable.
    let (known, fs) = unsafe {
        let mut fs: libc::statfs = std::mem::zeroed();
        (libc::fstatfs(file.as_raw_fd(), &mut fs) == 0, fs)
    };
    #[allow(clippy::unnecessary_cast)]
    if !known || !LOCAL.contains(&(fs.f_type as u32)) {
        return None;
    }
    // SAFETY: the descriptor is open for as long as `file` is borrowed. It was open before
    // anything was written to the files, so a write that failed since is reported.
    match unsafe { libc::syncfs(file.as_raw_fd()) } {
        0 => Some(Ok(())),
        _ => Some(Err(io::Error::last_os_error())),
    }
}

#[cfg(target_vendor = "apple")]
fn flush_to_system(file: &std::fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: the descriptor is open for as long as `file` is borrowed.
    match unsafe { libc::fsync(file.as_raw_fd()) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Fails when the drive cannot hold a file of `size` bytes (FAT32 ends at 4 GiB), where that can
/// be told at once. Making the file its full size first would tell too, but on FAT and exFAT the
/// system writes `size` zeros for it.
pub fn check_size_limit(file: &std::fs::File, size: u64) -> io::Result<()> {
    if size <= u64::from(u32::MAX) {
        return Ok(());
    }
    #[cfg(target_vendor = "apple")]
    let fits = {
        use std::os::fd::AsRawFd;
        // SAFETY: statfs is plain data; the descriptor is open and `fs` is writable.
        let (known, fs) = unsafe {
            let mut fs: libc::statfs = std::mem::zeroed();
            (libc::fstatfs(file.as_raw_fd(), &mut fs) == 0, fs)
        };
        !known || !fs.f_fstypename.iter().take(5).map(|&c| c as u8).eq(*b"msdos")
    };
    // Linux refuses to look past the largest size the drive takes. Positional writes, which these
    // files get, use no cursor.
    #[cfg(all(unix, not(target_vendor = "apple")))]
    let fits = {
        use std::io::{Seek, SeekFrom};
        let mut cursor = file;
        cursor.seek(SeekFrom::Start(size)).is_ok()
    };
    // Windows sets the size without writing the zeros.
    #[cfg(not(unix))]
    let fits = match file.set_len(size) {
        // "Invalid parameter" is how FAT32 refuses a size it cannot hold.
        Err(err) if err.raw_os_error() == Some(87) => false,
        sized => {
            sized?;
            true
        }
    };
    if fits {
        Ok(())
    } else {
        Err(io::ErrorKind::FileTooLarge.into())
    }
}

// Each write names its offset. A separate seek and write would race another part's cursor.
#[cfg(windows)]
fn write_all_at(file: &std::fs::File, mut bytes: &[u8], mut pos: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !bytes.is_empty() {
        match file.seek_write(bytes, pos) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                bytes = &bytes[n..];
                pos += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn write_all_vectored(file: &mut std::fs::File, chunks: &[Bytes]) -> io::Result<()> {
    let mut slices: Vec<IoSlice<'_>> = chunks.iter().map(|c| IoSlice::new(c)).collect();
    let mut rest: &mut [IoSlice<'_>] = &mut slices;
    while !rest.is_empty() {
        match file.write_vectored(rest) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "disk write returned 0")),
            Ok(n) => IoSlice::advance_slices(&mut rest, n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
