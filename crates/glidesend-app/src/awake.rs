//! Keeps the computer from going to sleep by itself while files move. The screen may still turn
//! off, and closing the lid or choosing Sleep still puts it to sleep. On Android the transfer
//! service does this.

use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;

/// Called as the first transfer starts (`true`) and the last one ends (`false`).
pub fn keep(on: bool) {
    static HOLDER: OnceLock<Sender<bool>> = OnceLock::new();
    // One thread for as long as GlideSend runs: Windows ties the request to the thread that made
    // it, and on Linux asking may wait for the desktop.
    let holder = HOLDER.get_or_init(|| {
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("keep-awake".into()).spawn(move || {
            let mut held = None;
            for on in rx {
                if on == held.is_some() {
                    continue;
                }
                // Dropping it lets the computer sleep again.
                held = if on { system::hold() } else { None };
                tracing::info!(
                    "the computer may sleep: {}",
                    if held.is_some() { "not while files move" } else { "yes" }
                );
            }
        });
        tx
    });
    let _ = holder.send(on);
}

#[cfg(windows)]
mod system {
    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }

    pub struct Hold;

    pub fn hold() -> Option<Hold> {
        // SAFETY: takes flags only; the state lasts until this thread changes it.
        (unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) } != 0).then_some(Hold)
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            // SAFETY: as above; no requirement left.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    /// NSActivityUserInitiated: no idle sleep, no App Nap.
    const USER_INITIATED: u64 = 0x00FF_FFFF;

    pub struct Hold(Retained<AnyObject>);

    pub fn hold() -> Option<Hold> {
        autoreleasepool(|_| {
            let reason = NSString::from_str("Files are being sent or received");
            // SAFETY: `processInfo` returns the shared object, and the activity it begins is an
            // object kept until it is ended below. Both may be used from any thread.
            let activity: Option<Retained<AnyObject>> = unsafe {
                let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
                msg_send![&*info, beginActivityWithOptions: USER_INITIATED, reason: &*reason]
            };
            activity.map(Hold)
        })
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            autoreleasepool(|_| {
                // SAFETY: the activity came from `beginActivityWithOptions:reason:` and ends once.
                unsafe {
                    let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
                    let _: () = msg_send![&*info, endActivity: &*self.0];
                }
            });
        }
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::collections::HashMap;
    use zbus::blocking::Connection;
    use zbus::zvariant::{OwnedObjectPath, Value};

    const REASON: &str = "Files are being sent or received";

    /// The desktop holds the request for as long as this connection lives.
    pub struct Hold(#[allow(dead_code)] Connection);

    pub fn hold() -> Option<Hold> {
        let bus = Connection::session().ok()?;
        match portal(&bus).or_else(|_| power_management(&bus)) {
            Ok(()) => Some(Hold(bus)),
            Err(err) => {
                tracing::info!("this desktop cannot be asked to stay awake: {err}");
                None
            }
        }
    }

    /// The desktop portal: GNOME, KDE Plasma and most others.
    fn portal(bus: &Connection) -> zbus::Result<()> {
        const SUSPEND: u32 = 4;
        let options = HashMap::from([("reason", Value::from(REASON))]);
        bus.call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Inhibit"),
            "Inhibit",
            &("", SUSPEND, options),
        )?
        .body()
        .deserialize::<OwnedObjectPath>()
        .map(|_| ())
    }

    /// The older service, which Xfce, MATE and KDE Plasma have.
    fn power_management(bus: &Connection) -> zbus::Result<()> {
        bus.call_method(
            Some("org.freedesktop.PowerManagement"),
            "/org/freedesktop/PowerManagement/Inhibit",
            Some("org.freedesktop.PowerManagement.Inhibit"),
            "Inhibit",
            &("GlideSend", REASON),
        )?
        .body()
        .deserialize::<u32>()
        .map(|_| ())
    }
}
