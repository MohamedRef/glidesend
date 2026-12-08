#![cfg(target_os = "android")]

include!("main.rs");

// Wry loads the shared library on Android and Dioxus looks up this entry point by name.
#[export_name = "main"]
pub extern "C" fn android_main() {
    main();
}
