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
#[cfg(any(unix, windows))]
use std::sync::Arc;
use tokio::sync::mpsc;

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

/// A file being written by a blocking thread. Chunks are queued without copying.
pub struct FileWriter {
    tx: Option<mpsc::Sender<Bytes>>,
    handle: Option<tokio::task::JoinHandle<io::Result<()>>>,
}

impl FileWriter {
    /// Creates `path` in `folder` (with the folders above it) on a blocking thread and starts
    /// writing. `queue_chunks` bounds how many network chunks may wait for the disk.
    pub fn create(folder: crate::folder::Folder, path: PathBuf, queue_chunks: usize) -> Self {
        let (tx, mut rx) = mpsc::channel::<Bytes>(queue_chunks.max(1));
        let handle = tokio::task::spawn_blocking(move || -> io::Result<()> {
            let mut file = folder.create(&path)?;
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
            }
            file.flush()?;
            Ok(())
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
        let handle = tokio::task::spawn_blocking(move || -> io::Result<()> {
            let mut pos = offset;
            while let Some(chunk) = rx.blocking_recv() {
                #[cfg(unix)]
                file.write_all_at(&chunk, pos)?;
                #[cfg(windows)]
                write_all_at(&file, &chunk, pos)?;
                pos += chunk.len() as u64;
                written.fetch_add(chunk.len() as u64, Ordering::Release);
            }
            Ok(())
        });
        Self { tx: Some(tx), handle: Some(handle) }
    }

    /// Waits until every queued chunk is on disk.
    pub async fn finish(mut self) -> io::Result<()> {
        self.tx = None;
        self.join().await
    }

    /// Stops writing and waits for the thread to exit, so the caller can safely delete the file
    /// (the thread can no longer create or write it afterwards).
    pub async fn abort(mut self) {
        self.tx = None;
        let _ = self.join().await;
    }

    async fn join(&mut self) -> io::Result<()> {
        let Some(handle) = self.handle.take() else {
            return Ok(());
        };
        match handle.await {
            Ok(res) => res,
            Err(e) => Err(io::Error::other(e.to_string())),
        }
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
