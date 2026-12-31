//! Sending to a receiver that takes only a few connections from one address, as the official
//! LocalSend does (eight): it hangs up on the next one before the handshake.
use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    generate_tls_identity, DeviceType, FileSource, GlideSendClient, GlideSendError, PeerDevice, ProtocolType,
    QueuedFile, RegisterDto, TransferTuningConfig,
};
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What the receiver saw.
#[derive(Default)]
struct Seen {
    open: AtomicUsize,
    refused: AtomicUsize,
    cancelled: AtomicBool,
    /// How often each file's upload came.
    uploads: Mutex<HashMap<String, usize>>,
}

/// A receiver over HTTPS with room for `limit` connections. The upload of the file `bad`, if any,
/// is answered 400, which ends a send.
async fn receiver(limit: usize, bad: Option<&'static str>) -> (PeerDevice, Arc<Seen>) {
    let identity = generate_tls_identity("LocalSend").unwrap();
    let tls = glidesend_core::crypto::build_rustls_server_config(&identity).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Seen::default());

    let (uploads, cancels) = (seen.clone(), seen.clone());
    let app = Router::new()
        .route(
            "/api/localsend/v2/prepare-upload",
            post(|Json(asked): Json<serde_json::Value>| async move {
                let tokens: HashMap<String, String> = asked["files"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(|id| (id.clone(), "token".into()))
                    .collect();
                Json(serde_json::json!({ "sessionId": "session", "files": tokens }))
            }),
        )
        .route(
            "/api/localsend/v2/upload",
            post(move |Query(query): Query<HashMap<String, String>>, body: axum::body::Bytes| async move {
                let id = query["fileId"].clone();
                let again = {
                    let mut uploads = uploads.uploads.lock().unwrap();
                    let count = uploads.entry(id.clone()).or_default();
                    *count += 1;
                    *count > 1
                };
                tokio::time::sleep(Duration::from_millis(30)).await;
                match body.len() {
                    // LocalSend takes a file it has seen no second time.
                    _ if again => StatusCode::FORBIDDEN,
                    _ if bad == Some(id.as_str()) => StatusCode::BAD_REQUEST,
                    _ => StatusCode::OK,
                }
            }),
        )
        .route(
            "/api/localsend/v2/cancel",
            post(move || async move { cancels.cancelled.store(true, Ordering::SeqCst) }),
        );

    let counts = seen.clone();
    tokio::spawn(async move {
        loop {
            let (tcp, _) = listener.accept().await.unwrap();
            if counts.open.load(Ordering::SeqCst) >= limit {
                counts.refused.fetch_add(1, Ordering::SeqCst);
                continue;
            }
            counts.open.fetch_add(1, Ordering::SeqCst);
            let (counts, app) = (counts.clone(), app.clone());
            let acceptor = tokio_rustls::TlsAcceptor::from(tls.clone());
            tokio::spawn(async move {
                if let Ok(tls) = acceptor.accept(tcp).await {
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(tls), TowerToHyperService::new(app))
                        .await;
                }
                counts.open.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    let peer = PeerDevice {
        alias: "LocalSend".into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: Some(DeviceType::Desktop),
        fingerprint: identity.fingerprint,
        ip: "127.0.0.1".parse().unwrap(),
        port,
        protocol: ProtocolType::Https,
        download: false,
    };
    (peer, seen)
}

/// Sends `count` small files, called f0, f1 and so on, six at a time.
async fn send(to: &PeerDevice, count: usize) -> Result<(), GlideSendError> {
    let me = generate_tls_identity("Sender").unwrap();
    let info = RegisterDto {
        alias: "Sender".into(),
        version: PROTOCOL_VERSION.into(),
        device_model: None,
        device_type: Some(DeviceType::Desktop),
        fingerprint: me.fingerprint.clone(),
        port: 1,
        protocol: ProtocolType::Https,
        download: false,
    };
    let files = (0..count)
        .map(|n| {
            let mut file = QueuedFile::new(FileSource::Bytes {
                data: bytes::Bytes::from(vec![n as u8; 20_000]),
                display_name: format!("photo {n}.jpg"),
                mime_type: "image/jpeg".into(),
            });
            file.id = format!("f{n}");
            file
        })
        .collect();
    let client = GlideSendClient::new(TransferTuningConfig::default(), Some(me)).unwrap();
    tokio::time::timeout(
        Duration::from_secs(30),
        client.send_files(&info, to, files, None, Arc::default(), None),
    )
    .await
    .expect("the send never ended")
}

/// Six files at a time to a receiver with room for three connections: the refused ones go again,
/// and the receiver sees each file once.
#[tokio::test]
async fn a_connection_the_receiver_has_no_room_for_does_not_end_the_send() {
    let (to, seen) = receiver(3, None).await;
    let result = send(&to, 24).await;
    assert!(result.is_ok(), "{result:?}");
    assert!(seen.refused.load(Ordering::SeqCst) > 0, "the limit was never met");
    let uploads = seen.uploads.lock().unwrap();
    assert_eq!(uploads.len(), 24);
    assert!(uploads.values().all(|&count| count == 1), "{uploads:?}");
}

/// A receiver that does not hear that a send is over stays busy with it and refuses the next.
#[tokio::test]
async fn a_send_that_fails_is_called_off_even_without_room_for_a_connection() {
    let (to, seen) = receiver(1, Some("f0")).await;
    let result = send(&to, 12).await;
    assert!(matches!(result, Err(GlideSendError::Protocol(_))), "{result:?}");
    assert!(seen.cancelled.load(Ordering::SeqCst), "the receiver never heard of it");
}

/// Nobody there any more: the attempts end.
#[tokio::test]
async fn a_receiver_that_left_ends_the_send() {
    let (to, _seen) = receiver(0, None).await;
    let result = send(&to, 3).await;
    assert!(matches!(result, Err(GlideSendError::Http(_))), "{result:?}");
}
