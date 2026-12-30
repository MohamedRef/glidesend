//! What browsers get from this device: the files shared by link ("Share via link").

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    FileSource, GlideSendServer, ProtocolType, QueuedFile, RegisterDto, ServerConfig, TransferTuningConfig,
};
use reqwest::{Method, RequestBuilder, Response};

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn tmpdir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ss_browser_{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Host {
    server: GlideSendServer,
    base: String,
}

impl Host {
    async fn start() -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move { while rx.recv().await.is_some() {} });
        let server = GlideSendServer::new(
            ServerConfig {
                bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
                destination_dir: tmpdir(),
                documents: None,
                self_info: RegisterDto {
                    alias: "srv".into(),
                    version: PROTOCOL_VERSION.into(),
                    device_model: None,
                    device_type: None,
                    fingerprint: "srvfp".into(),
                    port,
                    protocol: ProtocolType::Http,
                    download: false,
                },
                pin: None,
                auto_accept: true,
                tuning: TransferTuningConfig::default(),
                tls_identity: None,
                session_idle_timeout: Duration::from_secs(60),
            },
            tx,
        );
        let serving = server.clone();
        tokio::spawn(async move {
            let _ = serving.serve().await;
        });
        tokio::time::sleep(Duration::from_millis(250)).await;
        Self { server, base: format!("http://127.0.0.1:{port}/api/localsend/v2") }
    }

    /// The list a page gets, as it came: `serde_json::Value` would sort it.
    async fn list(&self) -> String {
        http().post(format!("{}/prepare-download", self.base)).send().await.unwrap().text().await.unwrap()
    }

    async fn visit(&self) -> String {
        let list: serde_json::Value = serde_json::from_str(&self.list().await).unwrap();
        list["sessionId"].as_str().unwrap().to_string()
    }

    fn ask(&self, method: Method, session: &str, file: &str) -> RequestBuilder {
        http().request(method, format!("{}/download?sessionId={session}&fileId={file}", self.base))
    }

    async fn status(&self, session: &str, file: &str) -> u16 {
        self.ask(Method::GET, session, file).send().await.unwrap().status().as_u16()
    }
}

fn text(t: &str) -> QueuedFile {
    QueuedFile::new(FileSource::from_text_message(t))
}

fn head<'a>(r: &'a Response, name: &str) -> &'a str {
    r.headers().get(name).map_or("", |v| v.to_str().unwrap())
}

/// A page stays good while files are added and taken away; what was taken away is gone at once,
/// and the end of the sharing or another PIN ends every visit.
#[tokio::test]
async fn an_open_share_page_outlives_changes_of_the_list() {
    let host = Host::start().await;
    let (a, b) = (text("a"), text("b"));
    host.server.set_web_share_files(vec![a.clone()]).await;
    let page = host.visit().await;

    host.server.set_web_share_files(vec![a.clone(), b.clone()]).await;
    assert_eq!(host.status(&page, &a.id).await, 200, "a file was added");
    host.server.set_web_share_files(vec![b.clone()]).await;
    assert_eq!(host.status(&page, &a.id).await, 404, "taken away");
    assert_eq!(host.status(&page, &b.id).await, 200);
    // Android's picker, opened or cancelled, sets the same files once more.
    host.server.set_web_share_files(vec![b.clone()]).await;
    assert_eq!(host.status(&page, &b.id).await, 200);
    host.server.update_pin(None).await;
    assert_eq!(host.status(&page, &b.id).await, 200, "the PIN stayed as it was");

    host.server.update_pin(Some("1234".into())).await;
    assert_eq!(host.status(&page, &b.id).await, 403, "another PIN");
    host.server.update_pin(None).await;
    let page = host.visit().await;
    host.server.set_web_share_files(Vec::new()).await;
    host.server.set_web_share_files(vec![b.clone()]).await;
    assert_eq!(host.status(&page, &b.id).await, 403, "the sharing had ended");
}

/// A browser whose download broke asks for the rest, and gets it while the file is the same.
#[tokio::test]
async fn a_broken_download_goes_on_from_where_it_stopped() {
    let host = Host::start().await;
    let path = tmpdir().join("data.bin");
    let data: Vec<u8> = (0..300_000u32).map(|n| (n % 251) as u8).collect();
    std::fs::write(&path, &data).unwrap();
    let file = QueuedFile::new(FileSource::from_path(path.clone()).await.unwrap());
    let id = file.id.clone();
    host.server.set_web_share_files(vec![file]).await;
    let page = host.visit().await;
    let get = || host.ask(Method::GET, &page, &id);

    let whole = get().send().await.unwrap();
    assert_eq!((whole.status().as_u16(), head(&whole, "accept-ranges")), (200, "bytes"));
    let etag = head(&whole, "etag").to_string();
    assert!(etag.starts_with('"'), "a weak tag cannot join parts: {etag}");
    assert_eq!(whole.bytes().await.unwrap(), data);

    let rest = get().header("range", "bytes=100000-").header("if-range", &etag).send().await.unwrap();
    assert_eq!(rest.status(), 206);
    assert_eq!(head(&rest, "content-range"), "bytes 100000-299999/300000");
    assert_eq!((head(&rest, "content-length"), head(&rest, "etag")), ("200000", etag.as_str()));
    assert_eq!(rest.bytes().await.unwrap(), data[100_000..]);

    let several = get().header("range", "bytes=0-1,5-6").send().await.unwrap();
    assert_eq!(several.status(), 200);
    assert_eq!(several.bytes().await.unwrap().len(), data.len());
    let past = get().header("range", "bytes=300000-").send().await.unwrap();
    assert_eq!((past.status().as_u16(), head(&past, "content-range")), (416, "bytes */300000"));
    let other = get().header("range", "bytes=5-").header("if-match", "\"other\"").send().await.unwrap();
    assert_eq!(other.status(), 412);

    // The page looks before it leaves for a file.
    let look = host.ask(Method::HEAD, &page, &id).send().await.unwrap();
    assert_eq!((look.status().as_u16(), head(&look, "content-length")), (200, "300000"));

    // The file changed meanwhile: from the start again, not two halves of two files.
    let changed = std::time::SystemTime::now() + Duration::from_secs(5);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(changed).unwrap();
    let anew = get().header("range", "bytes=100000-").header("if-range", &etag).send().await.unwrap();
    assert_eq!(anew.status(), 200);
    assert_ne!(head(&anew, "etag"), etag);
}

/// The page lists the files as their owner chose them, the same at every load.
#[tokio::test]
async fn files_are_listed_in_the_order_they_were_chosen() {
    let host = Host::start().await;
    let files: Vec<QueuedFile> = (1..=12).map(|n| text(&format!("{n}"))).collect();
    host.server.set_web_share_files(files.clone()).await;
    let list = host.list().await;
    let at: Vec<usize> = files.iter().map(|f| list.find(&format!("\"{}\":", f.id)).unwrap()).collect();
    assert!(at.is_sorted(), "{list}");
}
