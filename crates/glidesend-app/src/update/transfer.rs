//! One resumable, user-initiated update. GitHub's SHA-256 identifies the expected bytes.
//! Never append to a partial file without checking the server's byte range first.

use super::{verify_download, Failure, ReleaseFile};
use futures_util::StreamExt;
use reqwest::{header, Client, StatusCode};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::fs;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Pause,
    Cancel,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Paused { got: u64, interrupted: bool },
    Cancelled,
    Verified(PathBuf),
}

fn io(err: std::io::Error) -> Failure {
    Failure::Other(err.to_string())
}

// Two releases can reuse a name. Bind the checkpoint to the exact expected bytes.
fn partial(dir: &Path, file: &ReleaseFile) -> Result<PathBuf, Failure> {
    let digest = file
        .sha256
        .as_ref()
        .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(Failure::Damaged)?;
    if file.size == 0
        || file.name.contains(['/', '\\', ':'])
        || file.name.starts_with('.')
        || file.name.is_empty()
    {
        return Err(Failure::Damaged);
    }
    Ok(dir.join(format!("{digest}.part")))
}

pub fn discard(dir: &Path, file: &ReleaseFile) -> Result<(), Failure> {
    match std::fs::remove_file(partial(dir, file)?) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other.map_err(io),
    }
}

// Called only after a fresh GitHub check. Never install or trust a saved file by name alone.
pub async fn cached(dir: &Path, file: &ReleaseFile) -> Option<Outcome> {
    let part = partial(dir, file).ok()?;
    let path = dir.join(&file.name);
    if fs::try_exists(&path).await.ok()? {
        let expected = file.clone();
        if tokio::task::spawn_blocking(move || verify_download(&path, &expected)).await.ok()?.is_ok() {
            return Some(Outcome::Verified(dir.join(&file.name)));
        }
    }
    let got = fs::metadata(part).await.ok()?.len();
    (got > 0 && got <= file.size).then_some(Outcome::Paused { got, interrupted: false })
}

fn valid_range(header: &str, start: u64, size: u64) -> Option<u64> {
    let (range, total) = header.strip_prefix("bytes ")?.split_once('/')?;
    let (from, to) = range.split_once('-')?;
    let end = to.parse::<u64>().ok()?.checked_add(1)?;
    (from.parse::<u64>().ok()? == start && total.parse::<u64>().ok()? == size && end > start && end <= size)
        .then_some(end)
}

// Truncating a file does not reset its cursor. A replacement response starts at byte zero.
async fn restart(out: &mut fs::File) -> Result<(), Failure> {
    out.rewind().await.map_err(io)?;
    out.set_len(0).await.map_err(io)
}

struct Download<'a, F> {
    file: &'a ReleaseFile,
    out: fs::File,
    got: u64,
    progress: F,
}

impl<F: FnMut(u64, u8)> Download<'_, F> {
    async fn receive(&mut self, client: &Client, attempt: u8) -> Result<(), Failure> {
        // Always request a fresh redirect instead of reusing an expiring asset URL.
        let mut request = client
            .get(self.file.source(attempt))
            .header(header::ACCEPT, "application/octet-stream")
            .header(header::ACCEPT_ENCODING, "identity");
        if self.got > 0 {
            request = request.header(header::RANGE, format!("bytes={}-", self.got));
        }
        let response = request.send().await.map_err(|_| Failure::NoAnswer)?;
        let end = match response.status() {
            StatusCode::PARTIAL_CONTENT => response
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|h| h.to_str().ok())
                .and_then(|s| valid_range(s, self.got, self.file.size))
                .ok_or(Failure::NoAnswer)?,
            StatusCode::OK => {
                // Some proxies ignore Range. A full response must replace the old prefix.
                if response.content_length().is_some_and(|n| n != self.file.size) {
                    return Err(Failure::NoAnswer);
                }
                if self.got > 0 {
                    restart(&mut self.out).await?;
                    self.got = 0;
                }
                self.file.size
            }
            _ => return Err(Failure::NoAnswer),
        };
        if response.content_length().is_some_and(|n| n != end - self.got) {
            return Err(Failure::NoAnswer);
        }
        (self.progress)(self.got, 0);
        let mut stream = response.bytes_stream();
        while let Some(next) = stream.next().await {
            let bytes = next.map_err(|_| Failure::NoAnswer)?;
            if bytes.len() as u64 > end - self.got {
                return Err(Failure::Damaged);
            }
            self.out.write_all(&bytes).await.map_err(io)?;
            self.got += bytes.len() as u64;
            (self.progress)(self.got, 0);
        }
        if self.got != end {
            return Err(Failure::NoAnswer);
        }
        Ok(())
    }

    async fn run(&mut self, client: &Client, retry_delay: Duration) -> Result<(), Failure> {
        let mut retry = 0;
        while self.got < self.file.size {
            let result = self.receive(client, retry).await;
            self.out.flush().await.map_err(io)?;
            match result {
                Ok(()) => retry = 0,
                Err(Failure::NoAnswer) if retry < 4 => {
                    retry += 1;
                    (self.progress)(self.got, retry);
                    tokio::time::sleep(retry_delay * (1 << (retry - 1))).await;
                }
                Err(err) => return Err(err),
            }
        }
        Ok(())
    }
}

pub async fn download(
    file: &ReleaseFile,
    dir: &Path,
    control: oneshot::Receiver<Control>,
    progress: impl FnMut(u64, u8),
) -> Result<Outcome, Failure> {
    download_with(&super::http()?, file, dir, control, progress, Duration::from_secs(1)).await
}

async fn download_with(
    client: &Client,
    file: &ReleaseFile,
    dir: &Path,
    mut control: oneshot::Receiver<Control>,
    progress: impl FnMut(u64, u8),
    retry_delay: Duration,
) -> Result<Outcome, Failure> {
    let part = partial(dir, file)?;
    let path = dir.join(&file.name);
    fs::create_dir_all(dir).await.map_err(io)?;
    // Windows append-only handles cannot truncate the file when a server ignores Range.
    // Keep the existing bytes and position a writable handle at the resume offset.
    let mut out =
        fs::OpenOptions::new().create(true).write(true).truncate(false).open(&part).await.map_err(io)?;
    let mut got = out.seek(SeekFrom::End(0)).await.map_err(io)?;
    if got > file.size {
        restart(&mut out).await?;
        got = 0;
    }
    let mut transfer = Download { file, out, got, progress };
    (transfer.progress)(got, 0);
    let result = tokio::select! {
        biased;
        action = &mut control => Err(action.unwrap_or(Control::Pause)),
        result = transfer.run(client, retry_delay) => Ok(result),
    };
    // Keep the handle outside select so cancellation cannot race an in-flight file write.
    transfer.out.flush().await.map_err(io)?;
    let got = transfer.out.metadata().await.map_err(io)?.len();
    drop(transfer);
    match result {
        Err(Control::Cancel) => {
            discard(dir, file)?;
            return Ok(Outcome::Cancelled);
        }
        Err(Control::Pause) => return Ok(Outcome::Paused { got, interrupted: false }),
        Ok(Err(Failure::NoAnswer)) if got < file.size => {
            return Ok(Outcome::Paused { got, interrupted: true })
        }
        Ok(Err(Failure::Damaged)) => {
            discard(dir, file)?;
            return Err(Failure::Damaged);
        }
        Ok(Err(Failure::NoAnswer)) | Ok(Ok(())) => {}
        Ok(Err(err)) => return Err(err),
    }
    let expected = file.clone();
    let check_path = part.clone();
    let checked = tokio::task::spawn_blocking(move || verify_download(&check_path, &expected))
        .await
        .map_err(|err| Failure::Other(err.to_string()))?;
    if checked.is_err() {
        discard(dir, file)?;
        return Err(Failure::Damaged);
    }
    match control.try_recv() {
        Ok(Control::Cancel) => {
            discard(dir, file)?;
            return Ok(Outcome::Cancelled);
        }
        Ok(Control::Pause) => return Ok(Outcome::Paused { got, interrupted: false }),
        Err(_) => {}
    }
    fs::rename(&part, &path).await.map_err(io)?;
    // The app owns this folder. Remove obsolete packages only after the new one is safe.
    if let Ok(mut entries) = fs::read_dir(dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let checkpoint = name
                .strip_suffix(".part")
                .is_some_and(|stem| stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit()));
            let package = name.starts_with("glidesend-")
                && [".apk", ".zip", ".dmg", ".appimage", ".tar.gz", ".deb", ".rpm"]
                    .iter()
                    .any(|ext| name.ends_with(ext));
            if entry.path() != path && (checkpoint || package) {
                let _ = fs::remove_file(entry.path()).await;
            }
        }
    }
    Ok(Outcome::Verified(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use tokio::io::AsyncReadExt;
    use tokio::net::TcpListener;

    const FULL: &str = "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nabcdefghij";
    const REST: &str = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 3-9/10\r\nContent-Length: 7\r\nConnection: close\r\n\r\ndefghij";

    struct Case {
        client: Client,
        dir: PathBuf,
        file: ReleaseFile,
        requests: tokio::sync::mpsc::UnboundedReceiver<String>,
    }

    impl Drop for Case {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Case {
        // Loopback only. Production still requires HTTPS, including on redirects.
        async fn new(responses: &[&'static str]) -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let address = listener.local_addr().unwrap();
            let (tx, requests) = tokio::sync::mpsc::unbounded_channel();
            let script = responses.to_vec();
            tokio::spawn(async move {
                for response in script {
                    let (mut socket, _) = listener.accept().await.unwrap();
                    let mut req = Vec::new();
                    while !req.ends_with(b"\r\n\r\n") {
                        req.push(socket.read_u8().await.unwrap());
                    }
                    tx.send(String::from_utf8(req).unwrap().to_lowercase()).unwrap();
                    socket.write_all(response.as_bytes()).await.unwrap();
                    socket.shutdown().await.unwrap();
                }
            });
            let dir = std::env::temp_dir().join(format!("glidesend-update-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&dir).unwrap();
            let file = ReleaseFile {
                name: "GlideSend-test.apk".into(),
                url: format!("http://{address}/file"),
                size: 10,
                sha256: Some(format!("{:x}", Sha256::digest(b"abcdefghij"))),
                asset_id: None,
            };
            let client = Client::builder().no_proxy().timeout(Duration::from_secs(2)).build().unwrap();
            Self { client, dir, file, requests }
        }

        fn part(&self) -> PathBuf {
            partial(&self.dir, &self.file).unwrap()
        }

        async fn run(&self) -> Result<Outcome, Failure> {
            let (_tx, rx) = oneshot::channel();
            download_with(&self.client, &self.file, &self.dir, rx, |_, _| {}, Duration::ZERO).await
        }
    }

    #[tokio::test]
    async fn interrupted_body_resumes_with_the_exact_range_and_verifies_before_install() {
        let mut case = Case::new(&[&FULL[..FULL.len() - 7], REST]).await;
        let path = case.dir.join(&case.file.name);
        let other = case.dir.join("mine.part");
        std::fs::write(&other, b"keep").unwrap();
        let ready = Outcome::Verified(path.clone());
        assert_eq!(case.run().await, Ok(Outcome::Verified(path.clone())));
        assert!(!case.requests.try_recv().unwrap().contains("range:"));
        assert!(case.requests.try_recv().unwrap().contains("range: bytes=3-\r\n"));
        assert!(!case.part().exists());
        assert_eq!(std::fs::read(&path).unwrap(), b"abcdefghij");
        assert!(other.exists());
        assert_eq!(cached(&case.dir, &case.file).await, Some(ready));
        std::fs::write(&path, b"abcdefghix").unwrap();
        assert_eq!(cached(&case.dir, &case.file).await, None);
    }

    #[tokio::test]
    async fn a_full_response_to_a_range_replaces_the_prefix() {
        let mut case = Case::new(&[FULL]).await;
        std::fs::write(case.part(), b"xxx").unwrap();
        assert_eq!(case.run().await, Ok(Outcome::Verified(case.dir.join(&case.file.name))));
        assert!(case.requests.try_recv().unwrap().contains("range: bytes=3-\r\n"));
        assert_eq!(std::fs::read(case.dir.join(&case.file.name)).unwrap(), b"abcdefghij");
    }

    #[tokio::test]
    async fn oversized_checkpoint_restarts_at_zero_without_a_range() {
        let mut case = Case::new(&[FULL]).await;
        std::fs::write(case.part(), b"larger than the expected file").unwrap();
        let path = case.dir.join(&case.file.name);
        assert_eq!(case.run().await, Ok(Outcome::Verified(path.clone())));
        assert!(!case.requests.try_recv().unwrap().contains("range:"));
        assert_eq!(std::fs::read(path).unwrap(), b"abcdefghij");
    }

    #[tokio::test]
    async fn wrong_range_and_outage_preserve_progress_after_bounded_retries() {
        const BAD: &str =
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 4-9/10\r\nContent-Length: 6\r\n\r\nefghij";
        const OFFLINE: &str = "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n";
        let mut case = Case::new(&[BAD, OFFLINE, OFFLINE, OFFLINE, OFFLINE, REST]).await;
        std::fs::write(case.part(), b"abc").unwrap();
        assert_eq!(case.run().await, Ok(Outcome::Paused { got: 3, interrupted: true }));
        assert_eq!(case.requests.len(), 5);
        assert_eq!(std::fs::read(case.part()).unwrap(), b"abc");
        assert_eq!(cached(&case.dir, &case.file).await, Some(Outcome::Paused { got: 3, interrupted: false }));
        assert!(matches!(case.run().await, Ok(Outcome::Verified(_))));
        for _ in 0..6 {
            assert!(case.requests.try_recv().unwrap().contains("range: bytes=3-\r\n"));
        }
    }

    #[tokio::test]
    async fn pause_interrupts_backoff_then_resume_completes_the_same_download() {
        let case = Case::new(&[&FULL[..FULL.len() - 7], REST]).await;
        let (tx, rx) = oneshot::channel();
        let mut tx = Some(tx);
        let paused = download_with(
            &case.client,
            &case.file,
            &case.dir,
            rx,
            |got, retry| {
                if retry == 1 {
                    assert_eq!(got, 3);
                    tx.take().unwrap().send(Control::Pause).unwrap();
                }
            },
            Duration::from_secs(30),
        );
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), paused).await.unwrap(),
            Ok(Outcome::Paused { got: 3, interrupted: false })
        );
        assert_eq!(std::fs::read(case.part()).unwrap(), b"abc");
        assert!(matches!(case.run().await, Ok(Outcome::Verified(_))));
    }

    #[tokio::test]
    async fn cancel_never_publishes_a_partial_file_and_discards_the_checkpoint() {
        let case = Case::new(&[]).await;
        std::fs::write(case.part(), b"abc").unwrap();
        let (tx, rx) = oneshot::channel();
        tx.send(Control::Cancel).unwrap();
        assert_eq!(
            download_with(&case.client, &case.file, &case.dir, rx, |_, _| {}, Duration::ZERO).await,
            Ok(Outcome::Cancelled)
        );
        assert!(!case.part().exists());
        assert!(!case.dir.join(&case.file.name).exists());
        assert_eq!(discard(&case.dir, &case.file), Ok(()));
    }

    #[tokio::test]
    async fn cancel_while_reconnecting_stops_without_another_request() {
        let mut case = Case::new(&[&FULL[..FULL.len() - 7]]).await;
        let (tx, rx) = oneshot::channel();
        let mut tx = Some(tx);
        let task = download_with(
            &case.client,
            &case.file,
            &case.dir,
            rx,
            |got, retry| {
                if retry == 1 {
                    assert_eq!(got, 3);
                    tx.take().unwrap().send(Control::Cancel).unwrap();
                }
            },
            Duration::from_secs(30),
        );
        assert_eq!(tokio::time::timeout(Duration::from_secs(2), task).await.unwrap(), Ok(Outcome::Cancelled));
        assert!(!case.part().exists());
        assert_eq!(case.requests.len(), 1);
        assert!(case.requests.try_recv().is_ok());
    }

    #[tokio::test]
    async fn a_complete_checkpoint_is_verified_offline_and_never_fetched_again() {
        let case = Case::new(&[]).await;
        std::fs::write(case.part(), b"abcdefghij").unwrap();
        assert_eq!(case.run().await, Ok(Outcome::Verified(case.dir.join(&case.file.name))));
        assert!(!case.part().exists());
    }

    #[tokio::test]
    async fn corrupt_combined_bytes_cannot_be_installed() {
        let case = Case::new(&[REST]).await;
        std::fs::write(case.part(), b"xyz").unwrap();
        assert_eq!(case.run().await, Err(Failure::Damaged));
        assert!(!case.part().exists());
        assert!(!case.dir.join(&case.file.name).exists());
    }

    #[test]
    fn ranges_must_match_both_position_and_release_size() {
        assert_eq!(valid_range("bytes 3-9/10", 3, 10), Some(10));
        for wrong in [
            "bytes 0-9/10",
            "bytes 3-9/*",
            "bytes 3-2/10",
            "bytes 3-10/10",
            "bytes 3-9/11",
            "bytes 3-18446744073709551615/10",
        ] {
            assert_eq!(valid_range(wrong, 3, 10), None);
        }
    }
}
