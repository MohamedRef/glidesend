//! Sending files or a text to a phone.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

use super::crypto::{random, Client};
use super::endpoint::{new_id, EndpointInfo, QrCode};
use super::link::*;
use super::wire::*;
use super::{accepted, paired_key_encryption, paired_key_result};
use crate::event::*;

const PIECE: usize = 512 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Files(Vec<PathBuf>),
    Text(String),
}

pub struct Job<'a> {
    pub id: &'a str,
    pub my_name: &'a str,
    pub what: &'a What,
    /// The code the phone scanned, when it did.
    pub code: Option<&'a QrCode>,
    pub events: &'a Events,
    pub stop: &'a CancellationToken,
}

struct Going {
    path: PathBuf,
    size: u64,
    meta: FileMetadata,
}

fn kind_of(mime: &str, name: &str) -> i32 {
    match mime.split('/').next() {
        _ if name.to_ascii_lowercase().ends_with(".apk") => 3,
        Some("image") => 1,
        Some("video") => 2,
        Some("audio") => 4,
        _ => 0,
    }
}

async fn describe(paths: &[PathBuf]) -> Result<Vec<Going>, Failure> {
    let mut out = Vec::new();
    for path in paths {
        let meta = tokio::fs::metadata(path).await?;
        if !meta.is_file() {
            return Err(bad(format!("{} is not a file", path.display())));
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mime = mime_guess::from_path(path).first_or_octet_stream().to_string();
        out.push(Going {
            path: path.clone(),
            size: meta.len(),
            meta: FileMetadata {
                kind: Some(kind_of(&mime, &name)),
                name: Some(name),
                payload_id: Some(i64::from_le_bytes(random())),
                size: Some(meta.len() as i64),
                mime_type: Some(mime),
                id: Some(i64::from_le_bytes(random())),
            },
        });
    }
    Ok(out)
}

pub async fn send(addresses: &[SocketAddr], job: Job<'_>) -> Result<Outcome, Failure> {
    let mut stream = Err("no address".to_string());
    for address in addresses {
        stream = match tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(address)).await {
            Ok(Ok(stream)) => Ok(stream),
            Ok(Err(e)) => Err(format!("{address}: {e}")),
            Err(_) => Err(format!("{address}: no answer")),
        };
        if stream.is_ok() {
            break;
        }
    }
    let stream = stream.map_err(Failure::CannotConnect)?;

    let going = match job.what {
        What::Files(paths) => describe(paths).await?,
        What::Text(_) => Vec::new(),
    };
    let mut plain = Plain::new(stream);
    let request = ConnectionRequest {
        endpoint_id: Some(new_id()),
        endpoint_name: Some(job.my_name.as_bytes().to_vec()),
        mediums: vec![WIFI_LAN],
        endpoint_info: Some(EndpointInfo::computer(job.my_name).to_bytes()),
    };
    plain
        .write_offline(OfflineV1 { connection_request: Some(request), ..offline(CONNECTION_REQUEST) })
        .await?;
    let client = Client::new();
    plain.write(&client.init).await?;
    let keys = client.keys(&plain.read().await?).map_err(bad)?;
    plain.write(&client.finish).await?;
    plain.write_offline(accepted()).await?;
    let response = plain.read_offline(CONNECTION_RESPONSE).await?.connection_response.unwrap_or_default();
    if response.response == Some(2) {
        return Err(Failure::Rejected);
    }
    let _ = job.events.send(Event::Pin { id: job.id.into(), pin: keys.pin() });
    let (tx, mut rx) = plain.secure(&keys);
    let mut result = tokio::select! {
        result = talk(&tx, &mut rx, &keys.auth, going, &job) => result,
        () = job.stop.cancelled() => Err(Failure::Cancelled),
    };
    if let Err(Failure::Other(_)) = &result {
        // A phone that cancels and leaves at once can break the connection before its cancel was read.
        let said = async {
            loop {
                match rx.next().await {
                    Incoming::Closed(_) => return false,
                    incoming => {
                        if stopped(incoming).is_err() {
                            return true;
                        }
                    }
                }
            }
        };
        if tokio::time::timeout(Duration::from_millis(500), said).await == Ok(true) {
            result = Err(Failure::Cancelled);
        }
    }
    match &result {
        Ok(_) => tx.close().await,
        Err(_) => tx.call_off().await,
    }
    result
}

async fn talk(
    tx: &Sender,
    rx: &mut Receiver,
    auth: &[u8],
    going: Vec<Going>,
    job: &Job<'_>,
) -> Result<Outcome, Failure> {
    let setup = Duration::from_secs(30);
    tx.sharing(paired_key_encryption(job.code.map(|code| code.sign(auth)))).await?;
    rx.sharing(PAIRED_KEY_ENCRYPTION, setup).await?;
    tx.sharing(paired_key_result()).await?;
    rx.sharing(PAIRED_KEY_RESULT, setup).await?;

    let text = match job.what {
        What::Text(text) => {
            let link = is_link(text);
            let title: String = match link {
                true => text.split('/').nth(2).unwrap_or(text).into(),
                false => text.chars().take(40).collect(),
            };
            Some((
                text,
                TextMetadata {
                    title: Some(title),
                    kind: Some(if link { 2 } else { 1 }),
                    payload_id: Some(i64::from_le_bytes(random())),
                    size: Some(text.len() as i64),
                    id: Some(i64::from_le_bytes(random())),
                },
            ))
        }
        What::Files(_) => None,
    };
    let introduction = Introduction {
        files: going.iter().map(|g| g.meta.clone()).collect(),
        texts: text.iter().map(|t| t.1.clone()).collect(),
        wifi: vec![],
    };
    tx.sharing(FrameV1 { kind: Some(INTRODUCTION), introduction: Some(introduction), ..Default::default() })
        .await?;

    let answer = rx.sharing(RESPONSE, Duration::from_secs(120)).await?.response.unwrap_or_default();
    match answer.status {
        Some(ACCEPT) => {}
        Some(NOT_ENOUGH_SPACE) => return Err(Failure::NoSpace),
        Some(UNSUPPORTED) => return Err(bad("the phone does not take this kind")),
        Some(TIMED_OUT) => return Err(Failure::NotAnswered),
        _ => return Err(Failure::Rejected),
    }

    let mut out = Outcome::default();
    if let Some((text, meta)) = text {
        tx.bytes(meta.payload_id.unwrap_or_default(), text.as_bytes().to_vec()).await?;
        out.bytes = text.len() as u64;
        out.text = Some(text.clone());
    }
    for file in going {
        let id = file.meta.payload_id.unwrap_or_default();
        let mut source = tokio::fs::File::open(&file.path).await?;
        let mut offset = 0;
        while offset < file.size {
            let mut piece = Vec::with_capacity(PIECE);
            (&mut source).take((PIECE as u64).min(file.size - offset)).read_to_end(&mut piece).await?;
            if piece.is_empty() {
                return Err(bad(format!("{} got shorter while it was sent", file.path.display())));
            }
            let size = piece.len() as u64;
            tx.file(id, file.size, offset, piece, false).await?;
            offset += size;
            out.bytes += size;
            let _ = job.events.send(Event::Progress { id: job.id.into(), done: out.bytes });
            while let Some(incoming) = rx.waiting() {
                stopped(incoming)?;
            }
        }
        tx.file(id, file.size, offset, Vec::new(), true).await?;
        out.files.push(file.path);
    }

    // The receiver leaves once it has everything: that is its receipt. One that stays has had
    // all there is, too.
    let wait = async {
        loop {
            match rx.next().await {
                Incoming::Closed(why) if why == "closed" => return Ok(()),
                other => stopped(other)?,
            }
        }
    };
    match tokio::time::timeout(Duration::from_secs(60), wait).await {
        Ok(end) => end.map(|()| out),
        Err(_) => Err(bad("everything was sent, but the phone never said that it has it")),
    }
}

fn is_link(text: &str) -> bool {
    (text.starts_with("https://") || text.starts_with("http://"))
        && !text.trim().contains(char::is_whitespace)
}

fn stopped(incoming: Incoming) -> Result<(), Failure> {
    match incoming {
        Incoming::Bytes { data, .. } if is_cancel(&data) => Err(Failure::Cancelled),
        Incoming::PayloadCancelled => Err(Failure::Cancelled),
        Incoming::Closed(why) => Err(bad(format!("the phone left in the middle: {why}"))),
        _ => Ok(()),
    }
}
