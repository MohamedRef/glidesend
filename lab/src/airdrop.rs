//! AirDrop. It runs on Apple's own Wi-Fi link (AWDL), which only Apple's system drives, so this
//! app asks the Mac to send. Receiving needs nothing here: macOS does it by itself, into
//! Downloads. On Windows and Linux there is no AirDrop without a special Wi-Fi card and a
//! program that takes the card over, so it is shown there as not available.

use std::path::PathBuf;

use crate::event::Failure;

pub const HERE: bool = cfg!(target_os = "macos");

/// Opens the Mac's AirDrop window for `files`. Call it on the main thread. `done` hears once how
/// it ended; closing the window counts as [`Failure::Cancelled`].
#[cfg(target_os = "macos")]
pub fn send(files: &[PathBuf], done: impl FnOnce(Result<(), Failure>) + 'static) {
    mac::send(files, Box::new(done));
}

#[cfg(not(target_os = "macos"))]
pub fn send(_: &[PathBuf], done: impl FnOnce(Result<(), Failure>) + 'static) {
    done(Err(Failure::Other("AirDrop is only on Apple devices".into())));
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::RefCell;
    use std::path::PathBuf;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSSharingService, NSSharingServiceDelegate, NSSharingServiceNameSendViaAirDrop};
    use objc2_foundation::{NSArray, NSError, NSString, NSURL};

    use crate::event::Failure;

    type Done = Box<dyn FnOnce(Result<(), Failure>)>;

    struct Ivars {
        done: RefCell<Option<Done>>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "GlideLabAirDrop"]
        #[ivars = Ivars]
        struct Listener;

        unsafe impl NSObjectProtocol for Listener {}

        unsafe impl NSSharingServiceDelegate for Listener {
            #[unsafe(method(sharingService:didShareItems:))]
            fn did_share(&self, _: &NSSharingService, _: &NSArray) {
                self.finish(Ok(()));
            }

            #[unsafe(method(sharingService:didFailToShareItems:error:))]
            fn did_fail(&self, _: &NSSharingService, _: &NSArray, error: &NSError) {
                // NSUserCancelledError
                let cancelled = error.code() == 3072;
                let why = error.localizedDescription().to_string();
                self.finish(Err(if cancelled { Failure::Cancelled } else { Failure::Other(why) }));
            }
        }
    );

    impl Listener {
        fn new(done: Done, main: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(main).set_ivars(Ivars { done: RefCell::new(Some(done)) });
            unsafe { msg_send![super(this), init] }
        }

        fn finish(&self, result: Result<(), Failure>) {
            let done = self.ivars().done.borrow_mut().take();
            if let Some(done) = done {
                done(result);
            }
        }
    }

    thread_local! {
        /// The service keeps no hold of its delegate, so both stay here until the next send.
        static CURRENT: RefCell<Option<(Retained<NSSharingService>, Retained<Listener>)>> =
            const { RefCell::new(None) };
    }

    pub fn send(files: &[PathBuf], done: Done) {
        let Some(main) = MainThreadMarker::new() else {
            return done(Err(Failure::Other("AirDrop was asked for off the main thread".into())));
        };
        let service = unsafe { NSSharingService::sharingServiceNamed(NSSharingServiceNameSendViaAirDrop) };
        let Some(service) = service else {
            return done(Err(Failure::Other("this Mac has no AirDrop".into())));
        };
        let urls: Vec<Retained<AnyObject>> = files
            .iter()
            .map(|f| NSURL::fileURLWithPath(&NSString::from_str(&f.to_string_lossy())))
            .map(|url| Retained::into_super(Retained::into_super(url)))
            .collect();
        let items = NSArray::from_retained_slice(&urls);
        if !unsafe { service.canPerformWithItems(Some(&items)) } {
            return done(Err(Failure::Other(
                "AirDrop is off (turn on Wi-Fi and Bluetooth), or does not take these files".into(),
            )));
        }
        let listener = Listener::new(done, main);
        unsafe {
            service.setDelegate(Some(ProtocolObject::from_ref(&*listener)));
            service.performWithItems(&items);
        }
        CURRENT.with(|c| *c.borrow_mut() = Some((service, listener)));
    }
}
