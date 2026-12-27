//! The progress bar on GlideSend's icon in a Linux dock or taskbar, through the
//! `com.canonical.Unity.LauncherEntry` signal: KDE Plasma, Ubuntu's dock, Dash to Dock and Plank
//! draw it. Others take no notice. It names the installed desktop entry, so a copy run from the
//! archive or the AppImage without one shows none.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;

use zbus::blocking::Connection;
use zbus::zvariant::Value;

/// The desktop entry in the packages (packaging/linux/glidesend.desktop, under the name the
/// bundler gives it).
const APP: &str = "application://glidesend-app.desktop";

/// The bar at `permille`, or none below 0.
pub fn show(permille: i32) {
    static BAR: OnceLock<Sender<i32>> = OnceLock::new();
    // One connection for as long as GlideSend runs: a dock forgets the bar of one that ends.
    let bar = BAR.get_or_init(|| {
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("dock-progress".into()).spawn(move || {
            let connection = match Connection::session() {
                Ok(connection) => connection,
                Err(e) => return tracing::info!("no progress on the dock icon: {e}"),
            };
            for permille in rx {
                if let Err(e) = emit(&connection, permille) {
                    tracing::warn!("progress on the dock icon: {e}");
                }
            }
        });
        tx
    });
    let _ = bar.send(permille);
}

fn emit(connection: &Connection, permille: i32) -> zbus::Result<()> {
    let bar: HashMap<&str, Value<'_>> = HashMap::from([
        ("progress", Value::F64(f64::from(permille.clamp(0, 1000)) / 1000.0)),
        ("progress-visible", Value::Bool(permille >= 0)),
    ]);
    connection.emit_signal(
        None::<&str>,
        "/com/canonical/unity/launcherentry/glidesend",
        "com.canonical.Unity.LauncherEntry",
        "Update",
        &(APP, bar),
    )
}
