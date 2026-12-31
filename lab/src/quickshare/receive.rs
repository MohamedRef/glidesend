//! Taking files and texts from a phone.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use glidesend_core::sanitize::{resolve_non_colliding_path, sanitize_file_name, shown_name};

use super::crypto::Server;
use super::endpoint::EndpointInfo;
use super::link::*;
use super::wire::*;
use super::{accepted, paired_key_encryption, paired_key_result};
use crate::event::*;

/// How long the person here has to answer. The phone gives up after about a minute.
const ANSWER: Duration = Duration::from_secs(60);

struct Coming {
    path: PathBuf,
    part: PathBuf,
    file: tokio::fs::File,
    size: u64,
    got: u64,
}

pub async fn receive(stream: TcpStream, dir: PathBuf, events: Events, stop: CancellationToken) {
    let id = uuid::Uuid::new_v4().to_string();
    let mut started = false;
    let result = run(stream, &dir, &id, &events, &stop, &mut started).await;
    match &result {
        Ok(done) => {
            tracing::info!("Quick Share: received {} file(s), {} bytes", done.files.len(), done.bytes)
        }
        Err(why) => tracing::warn!("Quick Share: receiving ended: {why}"),
    }
    // A connection that never got as far as an offer (a phone only looking) is not a transfer.
    if started {
        let _ = events.send(Event::Finished { id, result });
    }
}

async fn run(
    stream: TcpStream,
    dir: &Path,
    id: &str,
    events: &Events,
    stop: &CancellationToken,
    started: &mut bool,
) -> Result<Outcome, Failure> {
    let mut plain = Plain::new(stream);
    let request = plain.read_offline(CONNECTION_REQUEST).await?.connection_request.unwrap_or_default();
    let info = request.endpoint_info.as_deref().and_then(EndpointInfo::from_bytes).unwrap_or_default();
    let from = info
        .name
        .or_else(|| request.endpoint_name.map(|n| String::from_utf8_lossy(&n).into_owned()))
        .map(|n| shown_name(&n, 60))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "Android".into());

    let server = Server::answer(plain.read().await?).map_err(bad)?;
    plain.write(&server.reply).await?;
    let keys = server.keys(&plain.read().await?).map_err(bad)?;
    // Both sides say yes to the connection itself; the question to the person comes later.
    plain.write_offline(accepted()).await?;
    let response = plain.read_offline(CONNECTION_RESPONSE).await?.connection_response.unwrap_or_default();
    if response.response != Some(1) && response.status != Some(0) {
        return Err(bad("the phone refused the connection"));
    }
    let (tx, mut rx) = plain.secure(&keys);
    let setup = Duration::from_secs(30);
    tx.sharing(paired_key_encryption(None)).await?;
    rx.sharing(PAIRED_KEY_ENCRYPTION, setup).await?;
    tx.sharing(paired_key_result()).await?;
    rx.sharing(PAIRED_KEY_RESULT, setup).await?;
    let intro = rx.sharing(INTRODUCTION, setup).await?.introduction.unwrap_or_default();

    let text = intro.texts.first().cloned();
    let offer = Offer {
        id: id.into(),
        proto: Proto::QuickShare,
        from: from.clone(),
        pin: Some(keys.pin()),
        files: intro
            .files
            .iter()
            .map(|f| {
                (sanitize_file_name(f.name.as_deref().unwrap_or("file")), f.size.unwrap_or(0).max(0) as u64)
            })
            .collect(),
        text: text.as_ref().map(|t| shown_name(t.title.as_deref().unwrap_or(""), 200)),
    };
    if offer.files.is_empty() && offer.text.is_none() {
        answer(&tx, UNSUPPORTED).await;
        return Err(bad("the phone sends something this app does not take (a Wi-Fi password or an app)"));
    }
    let total = offer.total();
    let (yes, asked) = oneshot::channel();
    *started = true;
    let _ = events.send(Event::Offered(offer.clone(), yes));

    // While the person thinks, the phone may give up.
    let accepted_here = tokio::select! {
        said = asked => said.unwrap_or(false),
        () = tokio::time::sleep(ANSWER) => {
            answer(&tx, TIMED_OUT).await;
            return Err(Failure::NotAnswered);
        }
        () = stop.cancelled() => false,
        gone = gave_up(&mut rx) => return Err(gone),
    };
    if !accepted_here {
        answer(&tx, REJECT).await;
        return Err(Failure::RejectedHere);
    }

    let mut coming = Files::default();
    let taken = async {
        for (meta, (name, size)) in intro.files.iter().zip(&offer.files) {
            let payload = meta.payload_id.ok_or_else(|| bad("a file without an id"))?;
            coming.open(dir, payload, name, *size).await?;
        }
        let _ = events.send(Event::Started {
            id: id.into(),
            proto: Proto::QuickShare,
            incoming: true,
            peer: from,
            total,
        });
        tx.sharing(FrameV1 {
            kind: Some(RESPONSE),
            response: Some(Response { status: Some(ACCEPT) }),
            ..Default::default()
        })
        .await?;
        take(&tx, &mut rx, &mut coming, text.as_ref(), id, events, stop).await
    }
    .await;
    match taken {
        Ok(outcome) => {
            tx.close().await;
            // Lets the phone close first, so that the goodbye reaches it.
            let _ = tokio::time::timeout(Duration::from_secs(3), async {
                while !matches!(rx.next().await, Incoming::Closed(_)) {}
            })
            .await;
            Ok(outcome)
        }
        Err(why) => {
            coming.discard().await;
            let _ = tx.sharing(FrameV1 { kind: Some(CANCEL), ..Default::default() }).await;
            tx.close().await;
            Err(why)
        }
    }
}

async fn answer(tx: &Sender, status: i32) {
    let response = Response { status: Some(status) };
    let _ =
        tx.sharing(FrameV1 { kind: Some(RESPONSE), response: Some(response), ..Default::default() }).await;
    // The phone reads the answer before it sees the end.
    tokio::time::sleep(Duration::from_millis(500)).await;
    tx.close().await;
}

/// Ends when the phone calls it off or leaves.
async fn gave_up(rx: &mut Receiver) -> Failure {
    loop {
        match rx.next().await {
            Incoming::Bytes { data, .. } if is_cancel(&data) => return Failure::Cancelled,
            Incoming::PayloadCancelled | Incoming::Closed(_) => return Failure::Cancelled,
            _ => {}
        }
    }
}

#[derive(Default)]
struct Files {
    open: HashMap<i64, Coming>,
    done: Vec<PathBuf>,
}

impl Files {
    async fn open(&mut self, dir: &Path, payload: i64, name: &str, size: u64) -> Result<(), Failure> {
        tokio::fs::create_dir_all(dir).await?;
        let path = resolve_non_colliding_path(dir, name)?;
        let part = dir.join(format!(".glidelab-{}.part", uuid::Uuid::new_v4()));
        let file = tokio::fs::File::create_new(&part).await?;
        let coming = Coming { path, part, file, size, got: 0 };
        if self.open.insert(payload, coming).is_some() {
            return Err(bad("two files with one id"));
        }
        Ok(())
    }

    /// Writes a piece; true once that file is whole.
    async fn write(
        &mut self,
        dir: &Path,
        id: i64,
        offset: i64,
        body: &[u8],
        last: bool,
    ) -> Result<bool, Failure> {
        let file = self.open.get_mut(&id).ok_or_else(|| bad("a piece of an unknown file"))?;
        if offset != file.got as i64 {
            return Err(bad(format!("a piece at {offset} where {} was due", file.got)));
        }
        file.got += body.len() as u64;
        if file.got > file.size {
            return Err(bad("a file longer than announced"));
        }
        file.file.write_all(body).await?;
        if !last {
            return Ok(false);
        }
        if file.got != file.size {
            return Err(bad(format!("a file of {} bytes ended at {}", file.size, file.got)));
        }
        let mut file = self.open.remove(&id).expect("just used");
        file.file.flush().await?;
        file.file.sync_all().await?;
        drop(file.file);
        // Another file may have taken the name since.
        if file.path.exists() {
            let name = file.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            file.path = resolve_non_colliding_path(dir, &name)?;
        }
        tokio::fs::rename(&file.part, &file.path).await?;
        self.done.push(file.path);
        Ok(true)
    }

    async fn discard(&mut self) {
        for (_, file) in self.open.drain() {
            drop(file.file);
            let _ = tokio::fs::remove_file(file.part).await;
        }
    }
}

async fn take(
    tx: &Sender,
    rx: &mut Receiver,
    files: &mut Files,
    text: Option<&TextMetadata>,
    id: &str,
    events: &Events,
    stop: &CancellationToken,
) -> Result<Outcome, Failure> {
    let _ = tx;
    let mut out = Outcome::default();
    let dir =
        files.open.values().next().and_then(|f| f.path.parent()).map(Path::to_path_buf).unwrap_or_default();
    let mut wants_text = text.is_some();
    while !files.open.is_empty() || wants_text {
        let next = tokio::select! {
            next = rx.next() => next,
            () = stop.cancelled() => return Err(Failure::Cancelled),
        };
        match next {
            Incoming::Chunk { id: payload, offset, body, last } => {
                files.write(&dir, payload, offset, &body, last).await?;
                out.bytes += body.len() as u64;
                let _ = events.send(Event::Progress { id: id.into(), done: out.bytes });
            }
            Incoming::Bytes { id: payload, data } => {
                if wants_text && text.and_then(|t| t.payload_id) == Some(payload) {
                    out.bytes += data.len() as u64;
                    out.text = Some(String::from_utf8_lossy(&data).into_owned());
                    wants_text = false;
                } else if files.open.contains_key(&payload) {
                    // Small files can come as one message.
                    files.write(&dir, payload, 0, &data, true).await?;
                    out.bytes += data.len() as u64;
                } else if is_cancel(&data) {
                    return Err(Failure::Cancelled);
                }
            }
            Incoming::PayloadCancelled => return Err(Failure::Cancelled),
            Incoming::Closed(why) => return Err(bad(format!("the phone left in the middle: {why}"))),
        }
    }
    out.files = std::mem::take(&mut files.done);
    Ok(out)
}
