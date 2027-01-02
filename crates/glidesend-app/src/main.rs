mod actions;
#[cfg(target_os = "linux")]
mod appdir;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod awake;
mod background;
mod battery;
mod clipsync;
#[cfg(debug_assertions)]
mod devpage;
mod diag;
mod drafts;
mod fastmode;
#[cfg(any(windows, target_os = "linux"))]
mod filemanager;
mod fit;
mod icons;
mod keep;
mod locale;
#[cfg(all(target_os = "macos", feature = "desktop"))]
mod menu_bar;
mod notice;
mod opened;
mod paste;
mod platform;
mod savefolder;
mod scanner;
#[cfg(windows)]
mod shellimage;
mod shortcut;
mod smaller;
mod state;
mod thumbs;
mod trash;
mod ui;
mod update;
mod voice;
mod whatsnew;

use dioxus::prelude::*;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

use crate::actions::{save_history, send_files, sync_transfer_service};
use crate::fastmode::{new_credentials, Action, FastInput, FastModeGuest, FastModeHost};
use crate::platform::{
    device_model, fast_mode_on_phone, init_platform_queue_channel, load_persisted_alias, load_pref,
    move_to_gallery, resolve_private_config_dir, set_transfer_service_active, show_transfer_notice,
    system_dark_mode, system_language, transfer_service_active, wifi_frequency, CAN_SAVE_TO_GALLERY,
};
use crate::state::{
    AppState, LangChoice, QuickSave, SendMode, TransferDirection, TransferFile, TransferStatus, UiAccent,
    UiTheme,
};
use crate::ui::AppShell;
use glidesend_core::discovery::local_ipv4_addresses;
use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    load_or_create_tls_identity, DeviceType, DiscoveryEvent, DiscoveryService, GlideSendClient,
    GlideSendServer, NetworkChange, NetworkWatch, NotSavedReason, ProtocolType, RegisterDto, ServerConfig,
    ServerEvent, TlsIdentity, TransferTuningConfig, DEFAULT_MULTICAST_ADDR, DEFAULT_PORT, WAKE_SETTLE,
};

/// The page's look. It goes into the page's head so the first paint already has it: a stylesheet
/// link is only added after the first render, which the window already shows, so the page used
/// to flash unstyled and then jump into place.
const MAIN_CSS: &str = include_str!("../assets/main.css");

#[cfg(feature = "desktop")]
use dioxus::desktop::Config as ShellConfig;
#[cfg(not(feature = "desktop"))]
use dioxus::mobile::Config as ShellConfig;

/// What Dioxus's page script needs and web views before Chrome 84 lack (Android 11's own, never
/// updated, is 83). Without it none of the app's scripts ran there: Back left the app from
/// anywhere, and the walkthrough did not open. A finished script is then only not cleaned up.
const OLD_WEB_VIEWS: &str =
    "window.WeakRef||(window.WeakRef=class{constructor(to){this.to=to}deref(){return this.to}});\
    window.FinalizationRegistry||(window.FinalizationRegistry=class{register(){}unregister(){}});";

/// The page's head: the theme's background, then the look. The background is in place from the
/// very first paint, in the theme and color the app opens in, instead of a white page until the
/// app draws.
fn page_head(theme: UiTheme, accent: UiAccent) -> String {
    let css = |(r, g, b): (u8, u8, u8)| format!("html{{background:#{r:02x}{g:02x}{b:02x}}}");
    let (light, dark) = accent.grounds();
    let ground = match theme {
        UiTheme::Light => css(light),
        UiTheme::Dark => css(dark),
        UiTheme::System => format!("{}@media (prefers-color-scheme:dark){{{}}}", css(light), css(dark)),
    };
    format!("<script>{OLD_WEB_VIEWS}</script><style>{ground}</style><style>{MAIN_CSS}</style>")
}

/// What the window opens with, the same on Android and the Mac: the look in the page's head and,
/// on Android, a web view that shows the window's own background (light or dark with the
/// system) or the chosen theme's until the page draws, instead of white.
fn shell_config() -> ShellConfig {
    let cfg_dir = resolve_private_config_dir();
    let theme = load_pref(&cfg_dir, "theme").and_then(|t| UiTheme::parse(&t)).unwrap_or(UiTheme::System);
    let accent = load_accent(&cfg_dir);
    let config = ShellConfig::new().with_custom_head(page_head(theme, accent));
    if !cfg!(target_os = "android") {
        return config;
    }
    let (light, dark) = accent.grounds();
    let ((r, g, b), alpha) = match theme {
        UiTheme::Light => (light, 255),
        UiTheme::Dark => (dark, 255),
        UiTheme::System => ((0, 0, 0), 0),
    };
    config.with_background_color((r, g, b, alpha))
}

/// The color picked in Settings, indigo until one is.
fn load_accent(cfg_dir: &std::path::Path) -> UiAccent {
    load_pref(cfg_dir, "accent").and_then(|a| UiAccent::parse(&a)).unwrap_or(UiAccent::Indigo)
}

fn main() {
    // Started by an update: the GlideSend it replaces ends first.
    crate::update::wait_for_earlier();
    crate::diag::init();

    #[cfg(feature = "desktop")]
    {
        // One GlideSend at a time on Windows and Linux: opening it again brings the running one
        // forward. Files the file manager started this one with go along.
        #[cfg(any(windows, target_os = "linux"))]
        {
            let config_dir = resolve_private_config_dir();
            let here = std::env::current_dir().unwrap_or_default();
            let given = crate::filemanager::given(std::env::args_os().skip(1), &here);
            if !given.is_empty() {
                if let Err(e) = crate::filemanager::leave(&config_dir, &given) {
                    tracing::warn!("files from the file manager could not be passed on: {e}");
                }
            }
            if !crate::platform::first_instance() {
                return;
            }
            crate::platform::hand_off_opened(crate::filemanager::take(&config_dir));
            crate::filemanager::offer(config_dir);
            // After the paths above were read against the folder GlideSend was started in.
            #[cfg(target_os = "linux")]
            crate::appdir::enter();
        }
        use dioxus::desktop::{LogicalSize, WindowBuilder};
        // Started at login with "Keep running in the background" on: no window until the icon
        // by the clock (or the menu bar) opens it.
        let config_dir = resolve_private_config_dir();
        crate::background::refresh_start_at_login(&config_dir);
        let hidden =
            crate::background::started_in_background() && crate::background::keep_running(&config_dir);
        if hidden {
            tracing::info!("started at login: waiting in the background");
            // No window, so none ever loses the focus: what comes is announced from the start.
            crate::platform::set_in_front(false);
        }
        let window = WindowBuilder::new()
            .with_visible(!hidden)
            .with_title("GlideSend")
            .with_inner_size(LogicalSize::new(960.0, 680.0))
            .with_min_inner_size(LogicalSize::new(400.0, 560.0));
        // A tap on one of GlideSend's notifications opens its chat, also when it starts the app.
        crate::platform::listen_for_alert_taps();
        // Files the system opens in GlideSend: Finder's Share menu (through the share
        // extension) and Open With. They can come before the app is up, even as what starts it.
        // Whether the window is in front decides whether news comes as a notification.
        #[allow(unused_mut)]
        let mut config = shell_config().with_window(window).with_custom_event_handler(|event, _| {
            use dioxus::desktop::tao::event::{Event, WindowEvent};
            match event {
                Event::Opened { urls } => {
                    crate::platform::hand_off_opened(
                        urls.iter().filter_map(|url| url.to_file_path().ok()).collect(),
                    );
                    // The files wait on the Devices page: the window may be hidden or minimized.
                    crate::platform::SHOW_WINDOW.notify_one();
                }
                Event::WindowEvent { event: WindowEvent::Focused(front), .. } => {
                    tracing::info!("window {}", if *front { "in front" } else { "behind other windows" });
                    crate::platform::set_in_front(*front)
                }
                // What was typed or sent a moment ago is saved before the app ends.
                Event::LoopDestroyed => {
                    crate::drafts::flush();
                    // Nobody can go on with what was half received once this run is gone.
                    glidesend_core::leftovers::finish(Duration::from_secs(2));
                    crate::keep::settle(Duration::from_secs(3));
                }
                // A click on the Dock icon while the window is hidden in the background.
                #[cfg(target_os = "macos")]
                Event::Reopen { has_visible_windows: false, .. } => crate::platform::SHOW_WINDOW.notify_one(),
                _ => {}
            }
        });
        // Not Dioxus's menu bar: it is in English in every language, and its Hide on Windows
        // hides the window where nothing brings it back. Copying and pasting by keys belong to
        // the page there. A Mac gets its own once the app is up (menu_bar.rs).
        config = config.with_menu(None::<dioxus::desktop::muda::Menu>);
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(icon) = window_icon(load_accent(&resolve_private_config_dir())) {
            config = config.with_icon(icon);
        }
        dioxus::LaunchBuilder::new().with_cfg(config).launch(App);
    }

    #[cfg(not(feature = "desktop"))]
    dioxus::LaunchBuilder::new().with_cfg(shell_config()).launch(App);
}

/// GlideSend's icon in the app's color, for the title bar, and for the taskbar on Windows and the
/// window list on Linux. Without one, Dioxus shows its own logo there. A Mac takes the icon from
/// the app bundle and the Dock (see `platform::show_app_color`).
#[cfg(all(feature = "desktop", any(windows, target_os = "linux")))]
pub(crate) fn window_icon(accent: UiAccent) -> Option<dioxus::desktop::tao::window::Icon> {
    let png: &[u8] = match accent {
        UiAccent::Indigo => include_bytes!("../icons/128x128@2x.png"),
        UiAccent::Teal => include_bytes!("../icons/dock-teal.png"),
        UiAccent::Coral => include_bytes!("../icons/dock-coral.png"),
    };
    let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().ok()?;
    let mut rgba = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut rgba).ok()?;
    // The file is 8-bit RGBA, which is what the window takes.
    if frame.color_type != png::ColorType::Rgba || frame.bit_depth != png::BitDepth::Eight {
        return None;
    }
    rgba.truncate(frame.buffer_size());
    dioxus::desktop::tao::window::Icon::from_rgba(rgba, frame.width, frame.height).ok()
}

/// Picks the TCP port to receive on: 53317 when free, else the next free one. Another
/// LocalSend app on the same computer usually holds 53317; peers learn the real port from
/// our announcements and from `/info`.
fn pick_receive_port(preferred: u16) -> u16 {
    (preferred..preferred.saturating_add(10))
        .find(|p| std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, *p)).is_ok())
        .unwrap_or(preferred)
}

#[component]
fn App() -> Element {
    let mut app_state = use_signal(bootstrap_initial_state);
    use_future(move || ui::scheduled_updates(app_state));
    use_future(move || crate::clipsync::watch(app_state));
    // Voice messages: WebKitGTK gives the page the microphone only while one is recorded.
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    use_hook(crate::platform::allow_microphone);
    use_future(move || crate::actions::resume_broken_sends(app_state));
    // The pictures and files that waited above a chat's message field when the app closed.
    // Then a voice message that was being recorded.
    use_future(move || async move {
        crate::actions::restore_drafts(app_state, crate::drafts::saved()).await;
        crate::actions::recover_recordings(app_state).await;
        crate::actions::sweep_copies(app_state);
    });
    #[cfg(feature = "desktop")]
    crate::background::use_background(app_state);
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    crate::menu_bar::use_menu_bar(app_state);
    #[cfg(debug_assertions)]
    devpage::use_dev_page();

    // The device's language, for the "System" language: Android reports it at start and
    // whenever it changes.
    use_future(move || async move {
        let mut lang_rx = system_language();
        loop {
            let tag = lang_rx.borrow_and_update().clone();
            if app_state.peek().system_lang != tag {
                let mut st = app_state.write();
                st.system_lang = tag;
                st.refresh_lang();
            }
            if lang_rx.changed().await.is_err() {
                break;
            }
        }
    });

    // The app icon in the color picked in Settings, from the start (Android keeps it between
    // runs; the Dock and the window icons are set anew each time).
    use_hook(move || crate::platform::show_app_color(app_state.peek().accent));

    // Android reports the system dark mode at start and whenever it changes.
    use_future(move || async move {
        let mut dark_rx = system_dark_mode();
        loop {
            let dark = *dark_rx.borrow_and_update();
            if app_state.peek().system_dark != dark {
                app_state.write().system_dark = dark;
            }
            if dark_rx.changed().await.is_err() {
                break;
            }
        }
    });

    // A tap on a notification opens the chat it is about, also when the tap started the app. On a
    // computer the window comes up as well (macOS brings the app forward, not a minimized window).
    use_future(move || async move {
        let mut taps = crate::platform::chat_requests();
        loop {
            let peer = taps.borrow_and_update().clone();
            if let Some(peer) = peer {
                crate::platform::unsent_replies_to_drafts();
                crate::ui::open_chat(app_state, peer);
                // Reply tapped with no text typed there (Windows, Linux): the message field takes the keys once the chat
                // is on screen.
                if crate::platform::take_compose_request() {
                    crate::ui::focus_composer();
                }
                #[cfg(feature = "desktop")]
                {
                    let window = dioxus::desktop::window();
                    window.set_minimized(false);
                    window.set_visible(true);
                    window.set_focus();
                }
            }
            if taps.changed().await.is_err() {
                break;
            }
        }
    });

    // On a small or enlarged screen the window opens no taller than the room there is.
    #[cfg(all(feature = "desktop", any(windows, target_os = "linux")))]
    use_hook(crate::platform::fit_window);

    // GlideSend opened again on Windows or Linux: the second start quit, and this window comes
    // forward. On a Mac: the Dock icon clicked while the window is hidden in the background.
    #[cfg(all(feature = "desktop", any(windows, target_os = "linux", target_os = "macos")))]
    use_future(move || async move {
        loop {
            crate::platform::SHOW_WINDOW.notified().await;
            let window = dioxus::desktop::window();
            window.set_minimized(false);
            window.set_visible(true);
            window.set_focus();
        }
    });

    // Accept or Decline under a request's notification: answered as from its card, while the
    // app stays where it is, behind other apps or not on screen.
    use_future(move || async move {
        loop {
            for (id, accept) in crate::platform::notice_answers().await {
                crate::actions::answer_from_notice(app_state, id, accept);
            }
        }
    });

    // A text typed under a notification's Reply: sent back to that device like one typed in its
    // chat, while the app stays where it is.
    use_future(move || async move {
        loop {
            for (peer, text) in crate::platform::notice_replies().await {
                crate::actions::send_reply(app_state, peer, text);
            }
        }
    });

    // "Turn off Receive" under Android's notification: the same as the switch on the main page.
    use_future(move || async move {
        loop {
            crate::platform::RECEIVE_OFF.notified().await;
            tracing::info!("notification: Turn off Receive tapped");
            crate::actions::set_receiving(app_state, false);
        }
    });

    // A tap on the dark Receive tile in Android's Quick Settings opened the app.
    use_future(move || async move {
        loop {
            crate::platform::RECEIVE_ON.notified().await;
            crate::actions::set_receiving(app_state, true);
        }
    });

    // The devices offered in Android's share sheet and on the held app icon follow the chats:
    // set again only when the list changes.
    let mut offered: Signal<Option<Vec<(String, String)>>> = use_signal(|| None);
    use_effect(move || {
        if !cfg!(target_os = "android") {
            return;
        }
        let targets = app_state.read().share_targets();
        if offered.peek().as_ref() != Some(&targets) {
            crate::platform::offer_share_targets(&targets);
            offered.set(Some(targets));
        }
    });

    // Fast Mode (Android): the buttons and the phone's answers reach the state machines in
    // fastmode.rs through one channel; they decide, and this task carries out what they return.
    // The phone either opens its own network (host) or joins a scanned one (guest), not both.
    use_future(move || async move {
        let Some(mut inputs) = crate::fastmode::take_inputs() else {
            return;
        };
        let mut host = FastModeHost::default();
        let mut guest = FastModeGuest::default();
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        let mut actions = if crate::platform::hosts_fast_mode() { host.on_launch() } else { Vec::new() };
        loop {
            for action in actions.drain(..) {
                note_fast_mode(&action);
                match action {
                    Action::ScanNetwork { after } => {
                        spawn(async move {
                            tokio::time::sleep(after).await;
                            crate::ui::start_network_scan(app_state);
                        });
                    }
                    Action::QueryGroup { after } if !after.is_zero() => {
                        spawn(async move {
                            tokio::time::sleep(after).await;
                            fast_mode_on_phone(&Action::QueryGroup { after: Duration::ZERO });
                        });
                    }
                    Action::CheckJoin { after } => {
                        spawn(async move {
                            tokio::time::sleep(after).await;
                            crate::fastmode::send(FastInput::JoinCheck);
                        });
                    }
                    Action::FindHost { address } => crate::ui::find_fast_mode_host(app_state, address),
                    other => fast_mode_on_phone(&other),
                }
            }
            let changed = {
                let st = app_state.peek();
                st.fast_mode != *host.state() || st.fast_join != *guest.state()
            };
            if changed {
                // Also ends the chats' links when the network closes or empties, or this phone
                // leaves the one it joined.
                let mut st = app_state.write();
                st.fast_mode_changed(host.state().clone(), guest.state().clone());
                crate::actions::save_history(&st);
            }
            actions = tokio::select! {
                input = inputs.recv() => match input {
                    Some(FastInput::Start) => {
                        let mut next = guest.leave();
                        next.extend(host.start(new_credentials(), wifi_frequency(), Instant::now()));
                        next
                    }
                    Some(FastInput::Stop) => host.stop(),
                    Some(FastInput::Join(network)) => {
                        let mut next = host.stop();
                        next.extend(guest.join(network, Instant::now()));
                        next
                    }
                    Some(FastInput::Leave) => guest.leave(),
                    Some(FastInput::JoinCheck) => guest.check(Instant::now()),
                    Some(FastInput::Host(event)) => {
                        let was_joined = matches!(guest.state(), crate::fastmode::FastJoin::Joined { .. });
                        let mut next = guest.on_event(&event);
                        if !was_joined && matches!(guest.state(), crate::fastmode::FastJoin::Joined { .. }) {
                            // For the scanner's timings (logcat, `RustStdoutStderr`).
                            let ms = guest.since_start().map_or(0, |d| d.as_millis());
                            eprintln!("glidesend fast join: on the network after {ms} ms");
                        }
                        next.extend(host.on_event(event));
                        next
                    }
                    None => break,
                },
                _ = tick.tick() => {
                    let transferring = app_state.peek().files_moving();
                    host.tick(Instant::now(), transferring)
                }
            };
        }
    });

    // This device's addresses, every 3 s on screen and every 15 s off it. Any change has the
    // devices on the network checked at once (see check_devices_now), and discovery starts again
    // (NetworkWatch). A new one means it joined another network (a phone's Fast Mode network, a
    // hotspot), where multicast often does not get through, so that network is scanned at once.
    use_future(move || async move {
        let mut watch = NetworkWatch::new();
        loop {
            let on_screen = crate::platform::app_on_screen();
            let every = if on_screen { ADDRESSES_EVERY } else { ADDRESSES_EVERY_OFF_SCREEN };
            tokio::select! {
                () = tokio::time::sleep(every) => {}
                // Back on screen: looked at now, not up to 15 s later. Off screen a phone hears no
                // announcements, so it also asks around for devices that came meanwhile.
                () = crate::platform::ON_SCREEN_AGAIN.notified() => {
                    let due = app_state.peek().return_scan_due(crate::state::unix_now());
                    if cfg!(target_os = "android") && due {
                        crate::ui::start_network_scan(app_state);
                    }
                }
            }
            // A computer that slept on the same address: who is there may have changed, and nothing
            // else would ask. A phone sleeps between two looks all the time; it asks around when
            // the app comes back on screen (above).
            let woke = watch.woke(every) && !cfg!(target_os = "android");
            if woke {
                tracing::info!("this computer slept: the devices are checked again");
                tokio::time::sleep(WAKE_SETTLE).await;
            }
            crate::battery::count(crate::battery::Job::AddressCheck);
            let Ok((now, networks)) = tokio::task::spawn_blocking(|| {
                let addresses = local_ipv4_addresses().into_iter().map(|ip| ip.to_string());
                (addresses.collect::<Vec<_>>(), NetworkWatch::networks())
            })
            .await
            else {
                continue;
            };
            let moved = now != app_state.peek().local_ips;
            if moved {
                app_state.write().local_ips = now;
            }
            // Wi-Fi lost or changed: the devices listed are asked now, and with no local
            // network left they all leave at once, instead of at the next presence round.
            if moved || woke {
                crate::actions::check_devices_now(app_state);
            }
            // Discovery starts again (see run_receiving), and scans a new network. A scan already
            // running covers the old one only: start_network_scan then runs another after it.
            match watch.note(networks, woke, Instant::now()) {
                Some(NetworkChange::Joined) => crate::platform::NETWORK_JOINED.notify_one(),
                Some(NetworkChange::Left) => crate::platform::NETWORK_LEFT.notify_one(),
                None => {}
            }
        }
    });

    // Computers: a picked folder can go while GlideSend runs, and come back (a USB drive).
    use_future(move || async move {
        if cfg!(target_os = "android") {
            return;
        }
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            crate::ui::follow_save_folder(app_state).await;
            if !app_state.peek().device_folders.is_empty() {
                crate::actions::sync_device_folders(app_state).await;
            }
        }
    });

    use_future(move || async move {
        let mut android_rx = init_platform_queue_channel();
        crate::opened::clear(&app_state.peek().config_dir);
        let (cfg_dir, self_info, save_to, pin, tuning) = {
            let st = app_state.peek();
            let tree = st.save_folder.as_ref().and_then(|p| p.tree.clone());
            (
                st.config_dir.clone(),
                st.self_info.clone(),
                crate::savefolder::folder(&st.destination_dir, tree.as_deref()),
                st.receive_pin.clone(),
                st.tuning.clone(),
            )
        };

        let (accept_everyone, accept_favorites) = {
            let st = app_state.read();
            (st.accepts_everyone(), st.quick_save_fingerprints())
        };
        let Ok(identity) = load_or_create_tls_identity(&cfg_dir) else {
            return;
        };
        let mut updated_info = self_info;
        updated_info.fingerprint = identity.fingerprint.clone();
        {
            let mut st = app_state.write();
            st.self_info = updated_info.clone();
            st.tls_identity = Some(identity.clone());
        }

        updated_info.port = pick_receive_port(updated_info.port);
        app_state.write().self_info.port = updated_info.port;

        let (srv_tx, mut srv_rx) = mpsc::unbounded_channel();
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), updated_info.port);
        let server = GlideSendServer::new(
            ServerConfig {
                bind_addr,
                destination_dir: save_to.dir,
                documents: save_to.documents,
                self_info: updated_info.clone(),
                pin,
                auto_accept: accept_everyone,
                tuning: tuning.clone(),
                tls_identity: Some(identity.clone()),
                session_idle_timeout: Duration::from_secs(60),
            },
            srv_tx,
        );
        server.update_quick_save_from(accept_favorites).await;
        if app_state.peek().receive_link {
            server.set_receive_link(true);
        }
        app_state.write().server_handle = Some(server.clone());
        crate::actions::sync_known_copies(&app_state.peek());
        crate::actions::sync_device_folders(app_state).await;

        // Receiving (the server and discovery) follows the Receive switch.
        let (disc_tx, mut disc_rx) = mpsc::unbounded_channel();
        spawn(async move {
            while let Some(DiscoveryEvent::PeerDiscovered(peer)) = disc_rx.recv().await {
                app_state.write().claim(peer);
            }
        });
        // A claim that would move or change a device known by its certificate is believed only
        // once that device answers at the claimed address over a connection pinned to it.
        {
            let (tuning, identity) = (tuning.clone(), identity.clone());
            spawn(async move {
                let Ok(client) = GlideSendClient::new(tuning, Some(identity)) else {
                    return;
                };
                loop {
                    crate::platform::PROVE_WAKE.notified().await;
                    // Taking the queue changes nothing on screen.
                    #[allow(deprecated)]
                    let claims = std::mem::take(&mut app_state.write_silent().to_prove);
                    for claim in claims {
                        let answer = client.probe(claim.ip, claim.port, PRESENCE_WAIT).await;
                        if let Some(proven) = answer.filter(|p| {
                            p.fingerprint == claim.fingerprint && p.protocol == ProtocolType::Https
                        }) {
                            app_state.write().found(proven);
                        }
                    }
                }
            });
        }
        // Devices that stop answering leave the list, and their chats say they left.
        spawn(watch_presence(app_state, tuning.clone(), identity.clone()));
        spawn(run_receiving(app_state, server.clone(), tuning, identity, disc_tx));

        // Files from GlideSend's picker go to the chat that opened it; files shared from
        // another app (on a computer: the Share menu, Open With) wait on the Devices page for
        // the user to pick a device, unless one was picked in Android's share sheet already.
        spawn(async move {
            while let Some(batch) = android_rx.recv().await {
                #[cfg(not(target_os = "android"))]
                let batch = {
                    let mut batch = batch;
                    let opened = crate::platform::queue_dropped(std::mem::take(&mut batch.paths)).await;
                    batch.files.extend(opened);
                    batch
                };
                let problem = crate::notice::pick_problem(batch.failed, batch.cut_at, app_state.peek().lang);
                if problem.is_some() {
                    app_state.write().status_banner = problem;
                }
                // A picture the keyboard pasted goes to the chat on screen.
                let on_screen = {
                    let st = app_state.peek();
                    (st.tab == crate::state::ActiveTab::Devices).then(|| st.open_chat.clone()).flatten()
                };
                let target = if batch.from_picker {
                    app_state.write().pick_target.take()
                } else if batch.pasted {
                    on_screen
                } else {
                    None
                };
                match (target, batch.to) {
                    // Picked in a chat, or pasted there: above its message field, to go with Send.
                    (Some(peer), _) => {
                        crate::actions::stage_files(app_state, peer, batch.files);
                        // ImagePaste.kt kept the picture: the oldest ones go, as with any paste.
                        #[cfg(target_os = "android")]
                        if batch.pasted {
                            let (dir, unsent) = {
                                let st = app_state.peek();
                                (crate::paste::folder(&st.config_dir), st.own_copies())
                            };
                            tokio::task::spawn_blocking(move || crate::paste::tidy(&dir, &unsent));
                        }
                    }
                    // Only a device GlideSend offered there: any app can name a shortcut in its
                    // share, and the person picked nothing else.
                    (None, Some(peer))
                        if !batch.files.is_empty()
                            && app_state.peek().share_targets().iter().any(|(key, _)| *key == peer) =>
                    {
                        tracing::info!(
                            "{} item(s) shared to a device from the share sheet",
                            batch.files.len()
                        );
                        send_files(app_state, peer.clone(), batch.files);
                        crate::ui::open_chat(app_state, peer);
                    }
                    (None, _) if batch.files.is_empty() => {}
                    (None, _) => {
                        crate::ui::change_selection(app_state, |queue| queue.extend(batch.files));
                        let mut st = app_state.write();
                        st.tab = crate::state::ActiveTab::Devices;
                        if !batch.from_picker {
                            st.open_chat = None;
                        }
                    }
                }
            }
        });

        // The transfer notification follows the transfer once a second. The same loop stops the
        // service once nothing wants it (notice::wants_service): while Receive is on it stays,
        // and its notification says GlideSend is ready for the next transfer. With no transfer
        // to follow it looks only every 10 s, and at once when a transfer starts
        // (platform::NOTICE_WAKE).
        if cfg!(target_os = "android") {
            spawn(async move {
                let mut shown: Option<(crate::notice::TransferNotice, crate::notice::NoticeActions)> = None;
                let mut ask_again_at = std::time::Instant::now();
                let mut following = false;
                loop {
                    let pause = if following { NOTICE_EVERY } else { NOTICE_EVERY_IDLE };
                    tokio::select! {
                        () = tokio::time::sleep(pause) => {}
                        () = crate::platform::NOTICE_WAKE.notified() => {}
                    }
                    crate::battery::count(crate::battery::Job::NoticeTick);
                    following = false;
                    crate::actions::follow_requests(&app_state.peek());
                    if !transfer_service_active() {
                        shown = None;
                        continue;
                    }
                    let now = std::time::Instant::now();
                    let (needed, wanted, notice, actions, lang) = {
                        let st = app_state.peek();
                        (
                            crate::notice::needs_transfer_service(&st),
                            crate::notice::wants_service(&st),
                            crate::notice::compose(&st, now),
                            crate::notice::notice_actions(&st),
                            st.lang,
                        )
                    };
                    following = needed;
                    if !wanted {
                        set_transfer_service_active(false);
                        shown = None;
                        continue;
                    }
                    // Android refused the service (the app was in the background then): asked
                    // again every few seconds while it is wanted, so it runs once it can.
                    if !crate::platform::transfer_service_running() && now >= ask_again_at {
                        set_transfer_service_active(true);
                        shown = None;
                        ask_again_at = now + Duration::from_secs(5);
                    }
                    let notice = if needed { notice } else { Some(crate::notice::ready_notice(lang)) };
                    if let Some(now_shown) =
                        notice.map(|n| (n, actions)).filter(|n| shown.as_ref() != Some(n))
                    {
                        show_transfer_notice(&now_shown.0, &now_shown.1);
                        shown = Some(now_shown);
                    }
                }
            });
        }

        // A Mac shows how far the bytes on their way are on the Dock icon: the bar of Android's
        // transfer notification, there while they move. So do Windows on the taskbar button and
        // the Linux docks that can (Plasma, Ubuntu's). It looks twice a second during a
        // transfer; with none it sleeps until one starts (DOCK_WAKE), or DOCK_EVERY_IDLE passes.
        if cfg!(any(target_os = "macos", windows, target_os = "linux")) {
            spawn(async move {
                let mut shown = crate::notice::NO_BAR;
                loop {
                    let (following, permille) = {
                        let st = app_state.peek();
                        if crate::notice::needs_transfer_service(&st) {
                            let bar = crate::notice::compose(&st, Instant::now())
                                .map_or(crate::notice::NO_BAR, |n| n.permille);
                            (true, bar)
                        } else {
                            (false, crate::notice::NO_BAR)
                        }
                    };
                    // Waiting for an answer moves nothing: no bar.
                    let permille = if permille < 0 { crate::notice::NO_BAR } else { permille };
                    if permille != shown {
                        crate::platform::show_dock_progress(permille);
                        shown = permille;
                    }
                    if following {
                        tokio::time::sleep(DOCK_EVERY).await;
                    } else {
                        tokio::select! {
                            () = tokio::time::sleep(DOCK_EVERY_IDLE) => {}
                            () = crate::platform::DOCK_WAKE.notified() => {}
                        }
                    }
                }
            });
        }

        // Files on their way to the gallery or the folder for their type, a few at a time. A big
        // one going to another drive takes minutes, in which other transfers go on.
        let (moved_tx, mut moved_rx) = mpsc::unbounded_channel::<(String, PathBuf, Option<PathBuf>)>();
        let moves = std::sync::Arc::new(tokio::sync::Semaphore::new(2));
        loop {
            let ev = tokio::select! {
                ev = srv_rx.recv() => ev,
                Some((file_id, from, to)) = moved_rx.recv() => {
                    #[allow(deprecated)]
                    let (over, due) =
                        file_put_away(&mut app_state.write_silent(), &file_id, &from, to, Instant::now());
                    if due {
                        drop(app_state.write());
                    }
                    if over {
                        crate::actions::copy_arrived_texts(app_state);
                        crate::actions::post_alerts(app_state);
                    }
                    continue;
                }
            };
            let Some(ev) = ev else { break };
            // Photos and videos move to the gallery (Android, when on) before their transfer
            // counts as done; the move runs off the UI thread.
            // A file that was here before stays where it is.
            if let ServerEvent::FileCompleted { session_id, file_id, saved_path, already_here: false } = &ev {
                // Not into a folder the user picked (in Settings or for this request): the user
                // chose where these go. Nor from inside a received folder, which stays whole.
                let (to_gallery, sort_into, root) = {
                    let st = app_state.read();
                    let own_folder = st
                        .transfers
                        .iter()
                        .filter(|t| t.session_id.as_deref() == Some(session_id.as_str()))
                        .any(|t| {
                            let of_device = st.device_folders.get(&t.peer);
                            t.save_to.is_some() || of_device.is_some_and(|p| saved_path.starts_with(&p.dir))
                        });
                    let ours = st.save_folder.is_none() && !own_folder;
                    (
                        CAN_SAVE_TO_GALLERY && st.save_to_gallery && ours,
                        // On a computer, into Pictures, Videos, Music or Documents (Settings,
                        // Receive).
                        st.sort_by_type && ours,
                        st.destination_dir.clone(),
                    )
                };
                if to_gallery || sort_into {
                    #[allow(deprecated)]
                    if let Some(t) = app_state.write_silent().received_mut(session_id) {
                        t.putting_away += 1;
                    }
                    let (id, from) = (file_id.clone(), saved_path.clone());
                    let (moved_tx, moves) = (moved_tx.clone(), moves.clone());
                    tokio::spawn(async move {
                        let _turn = moves.acquire_owned().await;
                        let file = from.clone();
                        let moved = tokio::task::spawn_blocking(move || {
                            let to = to_gallery.then(|| move_to_gallery(&file, &root)).flatten();
                            if to_gallery {
                                crate::platform::show_in_gallery(to.as_deref().unwrap_or(&file));
                            }
                            if !sort_into {
                                return to;
                            }
                            let now_at = to.clone().unwrap_or(file);
                            crate::platform::sort_by_type(&now_at, &root).or(to)
                        });
                        let _ = moved_tx.send((id, from, moved.await.ok().flatten()));
                    });
                }
            }
            // What happens to a transfer's files is drawn at its own pace
            // (`Transfer::file_event_due`), everything else at once.
            let file_of = match &ev {
                ServerEvent::FileResumed { session_id, .. }
                | ServerEvent::FileProgress { session_id, .. }
                | ServerEvent::FileCompleted { session_id, .. } => Some(session_id.clone()),
                _ => None,
            };
            match file_of {
                Some(session) => {
                    let now = std::time::Instant::now();
                    let (due, over) = {
                        #[allow(deprecated)]
                        let mut st = app_state.write_silent();
                        let before = st.received_mut(&session).map(|t| t.status);
                        handle_server_event(&mut st, ev);
                        match (before, st.received_mut(&session)) {
                            (Some(before), Some(t)) => (t.file_event_due(before, now), t.status != before),
                            _ => (false, false),
                        }
                    };
                    if due {
                        drop(app_state.write());
                    }
                    // The last file came: texts to copy and notifications wait for that.
                    if over {
                        crate::actions::copy_arrived_texts(app_state);
                        crate::actions::post_alerts(app_state);
                    }
                }
                None => {
                    let asked = match &ev {
                        ServerEvent::IncomingTransferRequest { session_id, files, .. } => {
                            Some((session_id.clone(), files.clone()))
                        }
                        _ => None,
                    };
                    handle_server_event(&mut app_state.write(), ev);
                    if let Some((session_id, files)) = asked {
                        crate::actions::look_for_what_is_here(app_state, session_id, files);
                    }
                    crate::actions::copy_arrived_texts(app_state);
                    crate::actions::post_alerts(app_state);
                }
            }
        }
    });

    // Right after opening, what is on screen is simply there: entrance animations are for what
    // comes later. The page and every row used to slide in at once. Opening ends a moment after
    // the page has drawn, not after a fixed time: a phone starting cold draws late, and a window
    // not on screen (hidden, a locked Mac) draws nothing until it shows.
    use_future(move || async move {
        let _ = document::eval(
            "await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
             await new Promise((r) => setTimeout(r, 400));
             return true;",
        )
        .await;
        app_state.write().opening = false;
    });

    // Settings → Send → Send shortcut: the key is held only while a device is picked there.
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    use_future(crate::shortcut::find_portal);
    #[cfg(feature = "desktop")]
    let shortcut_peer = app_state.read().shortcut_peer.clone().filter(|_| crate::shortcut::available());
    #[cfg(not(feature = "desktop"))]
    let shortcut_peer: Option<String> = None;

    rsx! {
        AppShell { app_state }
        if let Some(peer) = shortcut_peer {
            ShortcutHolder { key: "{peer}", app_state, peer }
        }
    }
}

/// Holds the send shortcut ([`crate::shortcut`]) on computers; nothing elsewhere.
#[component]
fn ShortcutHolder(app_state: Signal<AppState>, peer: String) -> Element {
    #[cfg(feature = "desktop")]
    {
        rsx! { crate::shortcut::SendShortcut { app_state, peer } }
    }
    #[cfg(not(feature = "desktop"))]
    {
        let _ = (app_state, peer);
        rsx! {}
    }
}

/// Runs the server while the Receive switch is on, and discovery always: finding devices to send
/// to does not depend on receiving, as in LocalSend. While receiving, discovery announces this
/// device and answers others; while not, it only listens, so other devices neither list nor
/// reach this one. A transfer coming in finishes before the server stops, because its next files
/// arrive on new connections.
async fn run_receiving(
    mut app_state: Signal<AppState>,
    server: GlideSendServer,
    tuning: TransferTuningConfig,
    identity: TlsIdentity,
    disc_tx: mpsc::UnboundedSender<DiscoveryEvent>,
) {
    let mut wanted = crate::actions::receive_switch(app_state.peek().receiving);
    let (err_tx, mut err_rx) = mpsc::unbounded_channel::<String>();
    let mut serving: Option<tokio::task::JoinHandle<()>> = None;
    // The discovery running now, and whether it announces this device.
    let mut discovering: Option<(bool, Option<tokio::task::JoinHandle<()>>)> = None;
    let mut discovery_ran = false;
    let mut starting = true;
    loop {
        let on = *wanted.borrow_and_update();
        let turned_on = !std::mem::take(&mut starting);
        if on && serving.is_none() {
            crate::actions::save_into_downloads(app_state, turned_on);
            app_state.write().server_error = None;
            // Another app (LocalSend) may have taken the port while Receive was off, or let the
            // standard one go: looked at each time, not only when GlideSend starts.
            let port = pick_receive_port(DEFAULT_PORT);
            if app_state.peek().self_info.port != port {
                tracing::info!("receiving moves to port {port}");
                server.update_port(port).await;
                app_state.write().self_info.port = port;
            }
            // The server runs on the tokio runtime; a failure (port taken, TLS error) comes back
            // so the Devices page can say why receiving is off instead of failing silently.
            let (srv, err_tx) = (server.clone(), err_tx.clone());
            let task = tokio::spawn(async move {
                if let Err(err) = srv.serve().await {
                    let _ = err_tx.send(err.to_string());
                }
            });
            // A server that cannot start (its port taken) fails at once: only one still up after
            // a moment has joined, and every chat says "You joined".
            tokio::time::sleep(SERVER_UP_WAIT).await;
            if !task.is_finished() {
                note_me(app_state, true);
            }
            serving = Some(task);
        } else if !on {
            if let Some(task) = serving.take() {
                let incoming = |st: &AppState| {
                    st.transfers
                        .iter()
                        .any(|t| t.direction == TransferDirection::Receiving && t.status.is_active())
                };
                while !*wanted.borrow() && incoming(&app_state.peek()) {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                if *wanted.borrow() {
                    // Turned on again meanwhile: keep receiving.
                    serving = Some(task);
                    continue;
                }
                task.abort();
                // Its port is free before the server starts again.
                let _ = task.await;
                note_me(app_state, false);
            }
        }
        if discovering.as_ref().map(|(announcing, _)| *announcing) != Some(on) {
            if let Some((_, Some(task))) = discovering.take() {
                task.abort();
                // Its socket is closed before the next one opens.
                let _ = task.await;
            }
            // Turning Receive off finds nobody new: no scan then.
            let scan = on || !discovery_ran;
            discovery_ran = true;
            discovering = Some((on, start_discovery(app_state, on, scan, &tuning, &identity, &disc_tx)));
        }
        let joined = tokio::select! {
            changed = wanted.changed() => {
                if changed.is_err() {
                    return;
                }
                continue;
            }
            // Multicast is joined network by network as discovery starts, and with no network
            // it cannot start at all: on a new one it starts again. So it does when one is gone,
            // as it may have been announcing from that address.
            () = crate::platform::NETWORK_JOINED.notified() => true,
            () = crate::platform::NETWORK_LEFT.notified() => false,
            Some(err) = err_rx.recv() => {
                app_state.write().server_error = Some(err);
                note_me(app_state, false);
                continue;
            }
        };
        tracing::info!(
            "{}: discovery starts again",
            if joined { "a new network" } else { "an address is gone" }
        );
        if let Some((announcing, task)) = discovering.take() {
            if let Some(task) = task {
                task.abort();
                let _ = task.await;
            }
            let task = start_discovery(app_state, announcing, joined, &tuning, &identity, &disc_tx);
            discovering = Some((announcing, task));
        }
    }
}

/// How long a new server gets to fail before it counts as up.
const SERVER_UP_WAIT: Duration = Duration::from_millis(400);

/// This device became visible to others, or stopped being: "You joined" or "You left" in every
/// chat, kept with the history.
fn note_me(mut app_state: Signal<AppState>, online: bool) {
    // A Mac asks once whether GlideSend may notify; asked as receiving starts, so that the
    // first thing received can already come as one.
    if online && app_state.peek().notifications {
        crate::platform::prepare_notifications();
    }
    let mut st = app_state.write();
    // Receive on: the Android service keeps GlideSend from being frozen in the background.
    crate::actions::sync_transfer_service(&st);
    if st.me_present(online) {
        save_history(&st);
        if online {
            crate::actions::stamp_alive(&st.config_dir);
        }
    }
}

/// How often a device seen by others notes that it is still up, so a quit is dated in its
/// next run's "You left". Off screen less often: a disk write each time.
const ALIVE_EVERY: Duration = Duration::from_secs(30);
const ALIVE_EVERY_OFF_SCREEN: Duration = Duration::from_secs(120);

/// How often this device's own addresses are looked at, on screen and off it.
const ADDRESSES_EVERY: Duration = Duration::from_secs(3);
const ADDRESSES_EVERY_OFF_SCREEN: Duration = Duration::from_secs(15);

/// How often the transfer notification follows a transfer, and how often it looks while there
/// is none (a starting transfer wakes it at once).
const NOTICE_EVERY: Duration = Duration::from_secs(1);
const NOTICE_EVERY_IDLE: Duration = Duration::from_secs(10);
/// How often the Dock progress bar follows a transfer on a Mac, and how often it looks while
/// there is none (a starting transfer wakes it at once).
const DOCK_EVERY: Duration = Duration::from_millis(500);
const DOCK_EVERY_IDLE: Duration = Duration::from_secs(10);

/// Starts discovery: announcing this device and answering others when `announcing`, else only
/// listening. Multicast always uses the standard port; announcements carry our real TCP port.
/// With `scan`, the network is scanned too, for the devices multicast does not reach; where
/// discovery cannot start it always is.
fn start_discovery(
    mut app_state: Signal<AppState>,
    announcing: bool,
    scan: bool,
    tuning: &TransferTuningConfig,
    identity: &TlsIdentity,
    disc_tx: &mpsc::UnboundedSender<DiscoveryEvent>,
) -> Option<tokio::task::JoinHandle<()>> {
    // As it is now: its model or type may have changed in Settings since GlideSend started.
    let me = app_state.peek().self_info.clone();
    match DiscoveryService::bind(DEFAULT_MULTICAST_ADDR, DEFAULT_PORT, me) {
        Ok(disc) => {
            app_state.write().discovery_error = None;
            let disc = disc
                .follow_alias(crate::actions::alias_updates(&app_state.peek().self_info.alias))
                .announcing(announcing)
                // The app's own scan also shows that it runs and tells the devices it finds
                // about this one. Both used to run at once, asking every address twice.
                .without_scan();
            if scan {
                crate::ui::start_network_scan(app_state);
            }
            GlideSendClient::new(tuning.clone(), Some(identity.clone())).ok().map(|client| {
                let tx = disc_tx.clone();
                tokio::spawn(async move { disc.run_loop(tx, client).await })
            })
        }
        Err(err) => {
            app_state.write().discovery_error = Some(err.to_string());
            crate::ui::start_network_scan(app_state);
            None
        }
    }
}

/// How often the devices on the network are checked.
const PRESENCE_TICK: Duration = Duration::from_secs(5);
/// How long a device may stay quiet before it is asked whether it is still there. GlideSend
/// announces itself every 30 s while receiving; other apps may only when they start.
const PRESENCE_QUIET: Duration = Duration::from_secs(20);
/// The same for the device whose chat is open: the person is looking at it, so it says Left
/// within about 15 s.
const PRESENCE_QUIET_OPEN: Duration = Duration::from_secs(5);
/// The same while the app is off screen, for every device: nobody looks, so a device is asked
/// only after it missed about four announcements. Each ask wakes the Wi-Fi radio; the Joined and
/// Left lines still come, a couple of minutes later at most.
const PRESENCE_QUIET_OFF_SCREEN: Duration = Duration::from_secs(120);
/// How long one ask waits for the answer.
pub const PRESENCE_WAIT: Duration = Duration::from_secs(3);
/// Asks left unanswered in a row before a device counts as gone: one can be lost on a busy
/// Wi-Fi.
const PRESENCE_MISSES: u8 = 2;

/// Keeps the devices on the network true. A device whose app closed, whose Receive switch went
/// off or that left the Wi-Fi says nothing, so one that stays quiet is asked for its `/info`;
/// after [`PRESENCE_MISSES`] unanswered asks it leaves the list and its chat says it left.
/// Joined and Left lines are saved with the history as they come.
async fn watch_presence(
    mut app_state: Signal<AppState>,
    tuning: TransferTuningConfig,
    identity: TlsIdentity,
) {
    let Ok(client) = GlideSendClient::new(tuning, Some(identity)) else {
        return;
    };
    let mut misses: HashMap<String, u8> = HashMap::new();
    let mut saved = app_state.peek().presence_events.last().cloned();
    let mut favorites = app_state.peek().favorites.clone();
    let mut tick = tokio::time::interval(PRESENCE_TICK);
    let mut stamped = Instant::now();
    // The battery log, while it is on, takes its samples here, on a tick that runs anyway.
    let mut battery: Option<crate::battery::Sampler> = None;
    // The diagnostic log notes the app going on and off screen, and the state every 5 minutes.
    let mut was_on_screen = None;
    let mut next_status = Instant::now();
    loop {
        tick.tick().await;
        let started = Instant::now();
        let on_screen = crate::platform::app_on_screen();
        {
            let st = app_state.peek();
            if crate::diag::extra_on(crate::diag::Extra::Battery) {
                let now = crate::state::unix_now();
                let ready = crate::notice::wants_service(&st);
                battery.get_or_insert_with(|| crate::battery::Sampler::start(&st.config_dir, now)).sample(
                    &st.config_dir,
                    now,
                    on_screen,
                    ready,
                );
            } else {
                battery = None;
            }
            if was_on_screen.replace(on_screen) != Some(on_screen) {
                tracing::info!("app {}", if on_screen { "on screen" } else { "off screen" });
            }
            if started >= next_status {
                next_status = started + Duration::from_secs(300);
                let running = st
                    .transfers
                    .iter()
                    .filter(|t| matches!(t.status, TransferStatus::Asking | TransferStatus::Running))
                    .count();
                tracing::info!(
                    "status: {}, Receive {}, {} device(s) on the network, {running} transfer(s) under way, transfer service {}",
                    if on_screen { "on screen" } else { "off screen" },
                    if st.receiving { "on" } else { "off" },
                    st.peers.len(),
                    if crate::platform::transfer_service_running() { "running" } else { "not running" }
                );
            }
        }
        let alive_every = if on_screen { ALIVE_EVERY } else { ALIVE_EVERY_OFF_SCREEN };
        if started.duration_since(stamped) >= alive_every {
            stamped = started;
            let st = app_state.peek();
            if st.me_visible() {
                crate::actions::stamp_alive(&st.config_dir);
            }
        }
        let (quiet_after, quiet_open) = if on_screen {
            (PRESENCE_QUIET, PRESENCE_QUIET_OPEN)
        } else {
            (PRESENCE_QUIET_OFF_SCREEN, PRESENCE_QUIET_OFF_SCREEN)
        };
        let quiet = app_state.peek().quiet_peers(started, quiet_after, quiet_open);
        misses.retain(|key, _| quiet.iter().any(|p| p.fingerprint == *key));
        if !quiet.is_empty() {
            crate::battery::count(crate::battery::Job::PresenceRound);
            crate::battery::count_n(crate::battery::Job::Probe, quiet.len() as u64);
        }
        let asks = quiet.iter().map(|p| client.probe(p.ip, p.port, PRESENCE_WAIT));
        let answers = futures_util::future::join_all(asks).await;
        for (peer, answer) in quiet.iter().zip(&answers) {
            tracing::debug!(
                target: "glidesend_app::presence",
                "still there? {:?} at {}: {}",
                peer.alias,
                peer.ip,
                if answer.as_ref().is_some_and(|a| a.fingerprint == peer.fingerprint) { "yes" } else { "no answer" }
            );
        }
        for (peer, answer) in quiet.iter().zip(answers) {
            let key = &peer.fingerprint;
            match answer {
                Some(found) if found.fingerprint == *key => {
                    misses.remove(key);
                    if app_state.peek().peers.get(key) == Some(&found) {
                        // Nothing to show: only when it was heard changes.
                        #[allow(deprecated)]
                        app_state.write_silent().heard.insert(key.clone(), Instant::now());
                    } else {
                        app_state.write().probed(found);
                    }
                }
                other => {
                    // Another device answers at that address now: it is listed in its own right.
                    if let Some(found) = other {
                        app_state.write().probed(found);
                    }
                    // It announced itself while the ask was out.
                    if app_state.peek().heard_since(key, started) {
                        misses.remove(key);
                        continue;
                    }
                    let missed = misses.entry(key.clone()).or_default();
                    *missed += 1;
                    if *missed >= PRESENCE_MISSES {
                        misses.remove(key);
                        app_state.write().went_away(key);
                    }
                }
            }
        }
        let st = app_state.peek();
        if st.presence_events.last() != saved.as_ref() {
            saved = st.presence_events.last().cloned();
            save_history(&st);
        }
        // A favorite that moved is asked at its new address after a restart.
        if st.favorites != favorites {
            favorites = st.favorites.clone();
            crate::actions::save_favorites(&st);
        }
    }
}

/// Applies what the server reports to the transfers. Every transfer is found by its session,
/// so several devices may send at once.
/// Fast Mode's steps in the diagnostic log, without the network's password; the checks it
/// repeats while waiting are left out.
fn note_fast_mode(action: &Action) {
    match action {
        Action::Create { ssid, band, .. } => tracing::info!("Fast Mode: opening network {ssid:?} ({band:?})"),
        Action::Join { ssid, .. } => tracing::info!("Fast Mode: joining network {ssid:?}"),
        Action::Remove => tracing::info!("Fast Mode: closing the network"),
        Action::Leave => tracing::info!("Fast Mode: leaving the network"),
        Action::FindHost { address } => tracing::info!("Fast Mode: looking for the host at {address}"),
        Action::QueryGroup { .. }
        | Action::ScanNetwork { .. }
        | Action::QueryLink
        | Action::CheckJoin { .. } => {}
    }
}

/// Each receiving event in the diagnostic log, but progress (several a second) and devices
/// announcing themselves (every few seconds; joining and leaving are logged in `state.rs`).
fn note_event(ev: &ServerEvent) {
    let id = |session: &str| session.chars().take(8).collect::<String>();
    match ev {
        ServerEvent::IncomingTransferRequest { session_id, peer, files, room, .. } => tracing::info!(
            "asking about {} file(s) from {:?} (session {}, room {})",
            files.len(),
            peer.alias,
            id(session_id),
            room.map_or_else(|| "unknown".to_string(), |r| format!("{r} bytes"))
        ),
        ServerEvent::SessionStarted { session_id, peer, files, continues, .. } => tracing::info!(
            "receiving {} file(s) from {:?} (session {}{})",
            files.len(),
            peer.alias,
            id(session_id),
            if continues.is_some() { ", going on from a broken transfer" } else { "" }
        ),
        ServerEvent::FileResumed { session_id, from_bytes, .. } => {
            tracing::info!("session {}: a file goes on from byte {from_bytes}", id(session_id))
        }
        ServerEvent::FileCompleted { session_id, saved_path, already_here, .. } => {
            let what = if *already_here { "here already:" } else { "saved" };
            tracing::info!("session {}: {what} {}", id(session_id), saved_path.display())
        }
        ServerEvent::MessageReceived { peer, .. } => tracing::info!("message from {:?}", peer.alias),
        ServerEvent::SessionStopped { session_id } => {
            tracing::info!("session {}: broke off, unfinished files kept", id(session_id))
        }
        ServerEvent::SessionCancelled { session_id } => {
            tracing::info!("session {}: cancelled", id(session_id))
        }
        ServerEvent::FileNotSaved { session_id, reason, .. } => {
            tracing::warn!("session {}: a file could not be saved: {reason:?}", id(session_id))
        }
        ServerEvent::NoRoom { session_id, needed, room } => {
            tracing::info!("session {}: no room ({needed} bytes needed, {room} free)", id(session_id))
        }
        ServerEvent::FileProgress { .. } | ServerEvent::PeerRegistered(_) => {}
    }
}

/// Saves the history while files keep arriving, at most every [`SAVE_WHILE_RECEIVING`]: if the app
/// ends in the middle, the chat still shows what came.
fn save_history_now_and_then(st: &AppState, now: std::time::Instant) {
    static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    if last.is_none_or(|at| now.saturating_duration_since(at) >= SAVE_WHILE_RECEIVING) {
        *last = Some(now);
        save_history(st);
    }
}

const SAVE_WHILE_RECEIVING: Duration = Duration::from_secs(10);

fn handle_server_event(st: &mut AppState, ev: ServerEvent) {
    note_event(&ev);
    let now = std::time::Instant::now();
    match ev {
        ServerEvent::PeerRegistered(peer) => {
            st.claim(peer);
        }
        ServerEvent::IncomingTransferRequest {
            session_id,
            peer,
            proven,
            files,
            decision_tx,
            continues,
            room,
        } => {
            let key = peer.fingerprint.clone();
            let unverified = st.note_sender(peer, proven);
            let list: Vec<TransferFile> = files.iter().map(TransferFile::from_dto).collect();
            // A sender going on with a transfer that stopped: its message here continues.
            let id = match continues.and_then(|old| {
                st.continue_received(&old, &key, session_id.clone(), list.clone(), TransferStatus::Asking)
            }) {
                Some(id) => id,
                None => st.add_transfer(TransferDirection::Receiving, key, list, TransferStatus::Asking),
            };
            if let Some(t) = st.transfer_mut(id) {
                t.session_id = Some(session_id);
                t.answer = Some(decision_tx);
                t.unverified = unverified;
                t.proven = proven;
                t.room = room;
                t.here.clear();
            }
            st.alert_request(id);
            // Android destroys a background app's connections within seconds. The service
            // keeps the sender's waiting request alive if the user steps away before answering.
            sync_transfer_service(st);
        }
        ServerEvent::SessionStarted { session_id, peer, proven, files, continues } => {
            let list: Vec<TransferFile> = files.iter().map(TransferFile::from_dto).collect();
            match st.received_mut(&session_id) {
                Some(t) => {
                    t.status = TransferStatus::Running;
                    t.take_files(list);
                    // The speed counts from here: the sender starts as soon as it is let in.
                    t.started.get_or_insert(now);
                }
                None => {
                    // Quick Save: nobody was asked.
                    let key = peer.fingerprint.clone();
                    let unverified = st.note_sender(peer, proven);
                    let id = match continues.and_then(|old| {
                        st.continue_received(
                            &old,
                            &key,
                            session_id.clone(),
                            list.clone(),
                            TransferStatus::Running,
                        )
                    }) {
                        Some(id) => id,
                        None => {
                            st.add_transfer(TransferDirection::Receiving, key, list, TransferStatus::Running)
                        }
                    };
                    if let Some(t) = st.transfer_mut(id) {
                        t.session_id = Some(session_id);
                        t.unverified = unverified;
                        t.proven = proven;
                        t.started.get_or_insert(now);
                    }
                }
            }
            sync_transfer_service(st);
            // Kept from now on: the files that came are not without a message if the app ends.
            save_history(st);
        }
        ServerEvent::FileResumed { session_id, file_id, from_bytes } => {
            // Bytes a broken transfer of this file had left here: shown as there already, and
            // not counted in this transfer's speed.
            let Some(t) = st.received_mut(&session_id) else {
                return;
            };
            if let Some(f) = t.file_mut(&file_id) {
                f.transferred = f.transferred.max(from_bytes);
                t.carried += from_bytes;
            }
        }
        ServerEvent::FileProgress { session_id, file_id, file_name, received_bytes, total_bytes } => {
            let Some(t) = st.received_mut(&session_id) else {
                return;
            };
            if !t.status.is_active() {
                return;
            }
            // Normally set when the session started; a transfer from before then counts from here.
            t.started.get_or_insert(now);
            match t.file_mut(&file_id) {
                // A file sent in parts reports from several connections at once, so an older,
                // smaller count can arrive after a newer one: keep the largest.
                Some(f) => {
                    f.transferred = f.transferred.max(received_bytes);
                    f.size = total_bytes;
                }
                None => t.files.push(TransferFile {
                    origin: None,
                    id: file_id,
                    name: file_name,
                    size: total_bytes,
                    transferred: received_bytes,
                    finished: false,
                    saved_path: None,
                    text: None,
                }),
            }
        }
        ServerEvent::FileCompleted { session_id, file_id, saved_path, already_here } => {
            let Some(t) = st.received_mut(&session_id) else {
                return;
            };
            if already_here {
                t.here.insert(file_id.clone(), saved_path.clone());
                t.already += 1;
            }
            t.started.get_or_insert(now);
            match t.file_mut(&file_id) {
                Some(f) => {
                    f.transferred = f.size;
                    f.finished = true;
                    f.saved_path = Some(saved_path);
                }
                // An empty file completes without any progress event before it.
                None => t.files.push(TransferFile {
                    origin: None,
                    id: file_id,
                    name: saved_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    size: 0,
                    transferred: 0,
                    finished: true,
                    saved_path: Some(saved_path),
                    text: None,
                }),
            }
            let id = t.id;
            all_here(st, id, now);
        }
        ServerEvent::MessageReceived { peer, proven, file } => {
            // Quick Save took a message: it is in the chat at once, and nothing was saved.
            let key = peer.fingerprint.clone();
            let unverified = st.note_sender(peer, proven);
            let id = st.add_transfer(
                TransferDirection::Receiving,
                key.clone(),
                vec![TransferFile::from_dto(&file)],
                TransferStatus::Done,
            );
            if let Some(t) = st.transfer_mut(id) {
                t.arrived(now);
                t.unverified = unverified;
                t.proven = proven;
            }
            st.note_text_arrived(id);
            st.alert_arrival(id);
            if st.chat_on_screen() != Some(key.as_str()) {
                let alias = st.alias_of(&key);
                let msg = st.lang.format("common.message_from_alias", &[("alias", alias.to_string())]);
                st.say_about(&key, msg);
            }
            save_history(st);
        }
        ServerEvent::SessionStopped { session_id } => {
            // The sender broke it off; what arrived is kept for a while so that it can go on
            // from there, in this same message (`continues`). It shows where it stopped.
            let Some(t) = st.received_mut(&session_id) else {
                return;
            };
            if t.status.is_active() {
                // An error already there says why it stopped (`FileNotSaved`).
                t.status = TransferStatus::Failed;
                t.answer = None;
                t.finished = None;
                let id = t.id;
                st.take_places(id);
                sync_transfer_service(st);
                save_history(st);
            }
        }
        ServerEvent::FileNotSaved { session_id, file_name, reason, .. } => {
            // Shown once the transfer is over: a sender may go on with its other files.
            let lang = st.lang;
            if let Some(t) = st.received_mut(&session_id).filter(|t| t.status.is_active()) {
                t.error.get_or_insert_with(|| not_saved_text(lang, &file_name, reason));
            }
        }
        ServerEvent::NoRoom { session_id, needed, room } => {
            // Accepted, but the space went in the meantime (something else filled the disk).
            let lang = st.lang;
            let Some(t) = st.received_mut(&session_id) else {
                return;
            };
            t.status = TransferStatus::Failed;
            t.answer = None;
            t.finished = None;
            t.room = Some(room);
            t.error = Some(no_room_text(lang, needed, room));
            sync_transfer_service(st);
            save_history(st);
        }
        ServerEvent::SessionCancelled { session_id } => {
            // A request the sender gave up on or nobody answered in time, or a transfer the
            // sender or this receiver stopped.
            let Some(t) = st.received_mut(&session_id) else {
                return;
            };
            if t.status.is_active() {
                // With files that could not be saved it failed, and says why.
                t.status = if t.error.is_some() { TransferStatus::Failed } else { TransferStatus::Cancelled };
                t.answer = None;
                t.finished = None;
                let id = t.id;
                st.take_places(id);
                sync_transfer_service(st);
                save_history(st);
            }
        }
    }
}

/// Ends a received transfer once all of its files are here and in their place. Returns whether
/// it did.
fn all_here(st: &mut AppState, id: u64, now: Instant) -> bool {
    let lang = st.lang;
    let open_chat = st.chat_on_screen().map(str::to_string);
    let Some(t) = st.transfer_mut(id) else {
        return false;
    };
    if t.putting_away > 0 || !t.all_finished() {
        // One that broke off meanwhile: what came of it is kept with the history.
        if t.status.is_active() {
            save_history_now_and_then(st, now);
        } else {
            save_history(st);
        }
        return false;
    }
    t.status = TransferStatus::Done;
    t.finished = Some(now);
    let (id, peer, count, is_text) = (t.id, t.peer.clone(), t.files.len(), t.is_text());
    st.take_places(id);
    st.note_text_arrived(id);
    st.alert_arrival(id);
    // Said once the files are there, unless their chat is on screen anyway.
    if open_chat.as_deref() != Some(peer.as_str()) {
        let alias = st.alias_of(&peer);
        let msg = if is_text {
            lang.format("common.message_from_alias", &[("alias", alias.to_string())])
        } else {
            lang.plural("main.files_from_alias", count as u64, &[("alias", alias.to_string())])
        };
        st.say_about(&peer, msg);
    }
    sync_transfer_service(st);
    save_history(st);
    true
}

/// A file that came was moved from `from`, where it was received, to `to`, or stays there.
/// Returns whether that ended its transfer, and whether to draw it now. The transfer may be
/// going on in another session by now, so it is found by the file.
fn file_put_away(
    st: &mut AppState,
    file_id: &str,
    from: &std::path::Path,
    to: Option<PathBuf>,
    now: Instant,
) -> (bool, bool) {
    let of_it = |f: &TransferFile| f.id == file_id && f.saved_path.as_deref() == Some(from);
    let Some(t) = st.transfers.iter_mut().rev().find(|t| t.putting_away > 0 && t.files.iter().any(of_it))
    else {
        return (false, false);
    };
    t.putting_away -= 1;
    if let (Some(to), Some(f)) = (to, t.files.iter_mut().find(|f| of_it(f))) {
        f.saved_path = Some(to);
    }
    let (id, due) = (t.id, t.progress_due(now) || !t.status.is_active());
    let over = all_here(st, id, now);
    (over, over || due)
}

fn no_room_text(lang: crate::locale::UiLang, needed: u64, room: u64) -> String {
    lang.format(
        "main.not_enough_space_here_these_files",
        &[("value", crate::ui::format_size(needed)), ("value2", crate::ui::format_size(room))],
    )
}

/// Why a file that was coming in is not here, for its transfer.
fn not_saved_text(lang: crate::locale::UiLang, file: &str, reason: NotSavedReason) -> String {
    let key = match reason {
        NotSavedReason::NoRoom { needed, room } => return no_room_text(lang, needed, room),
        NotSavedReason::NotAllowed => "main.not_saved_not_allowed",
        NotSavedReason::DriveGone => "main.not_saved_drive_gone",
        NotSavedReason::TooBig => "main.not_saved_too_big",
        NotSavedReason::Other => "main.not_saved",
    };
    let name = file.rsplit('/').next().unwrap_or(file);
    lang.format(key, &[("name", name.to_string())])
}

/// A device type as Settings saves it ("mobile", "desktop", ...).
pub fn parse_device_type(s: &str) -> Option<DeviceType> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

fn bootstrap_initial_state() -> AppState {
    let is_mobile = cfg!(target_os = "android") || cfg!(target_os = "ios");
    let cfg_dir = resolve_private_config_dir();
    // Before this run writes anything there: a first start is told apart from an update by it.
    let whats_new = crate::whatsnew::at_start(&cfg_dir);
    crate::platform::keep_private(&cfg_dir);
    crate::diag::set_dir(&cfg_dir);
    tracing::info!(
        "GlideSend {} started on {} {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    // The extra logs count only while the developer options are on.
    let developer = load_pref(&cfg_dir, "developer").as_deref() == Some("on");
    if developer {
        crate::diag::set_extras(&crate::diag::parse_extras(
            &load_pref(&cfg_dir, "extra_logs").unwrap_or_default(),
        ));
    }
    if cfg!(target_os = "android") {
        crate::diag::note_earlier_exits(&cfg_dir);
    }
    let crash_note = crate::diag::take_crash(&cfg_dir);
    crate::update::remove_old_files();
    if let Some(line) = &crash_note {
        tracing::info!("the last run ended in a crash ({line}); the log is offered");
    }
    let lang_choice =
        load_pref(&cfg_dir, "lang").and_then(|l| LangChoice::parse(&l)).unwrap_or(LangChoice::System);
    let theme = load_pref(&cfg_dir, "theme").and_then(|t| UiTheme::parse(&t)).unwrap_or(UiTheme::System);
    // The name others see: the one typed in, else the device's own name.
    let own_name = crate::platform::own_name();
    let alias = load_persisted_alias(&cfg_dir).unwrap_or_else(|| own_name.clone());
    let ips: Vec<String> = local_ipv4_addresses().into_iter().map(|ip| ip.to_string()).collect();
    let dest_dir = dirs::download_dir().unwrap_or_else(|| {
        if cfg!(target_os = "android") {
            crate::platform::public_downloads().unwrap_or_else(|| cfg_dir.join("downloads"))
        } else {
            // Linux without xdg-user-dirs has no Downloads folder on record: the one in the home
            // folder, not one beside wherever the app was started from (`/` from a launcher).
            dirs::home_dir().map_or_else(|| PathBuf::from("./downloads"), |home| home.join("Downloads"))
        }
    });

    let self_info =
        RegisterDto {
            alias,
            version: PROTOCOL_VERSION.to_string(),
            // A saved model that is only what GlideSend used to show by itself (maker and model)
            // gives way to the device's name.
            device_model: Some(
                load_pref(&cfg_dir, "device_model")
                    .filter(|saved| Some(saved) != crate::platform::plain_device_model().as_ref())
                    .unwrap_or_else(device_model),
            ),
            device_type: Some(
                load_pref(&cfg_dir, "device_type")
                    .and_then(|t| parse_device_type(&t))
                    .unwrap_or(if is_mobile { DeviceType::Mobile } else { DeviceType::Desktop }),
            ),
            fingerprint: "initializing".to_string(),
            port: DEFAULT_PORT,
            protocol: ProtocolType::Https,
            download: false,
        };

    let mut state = AppState::new(cfg_dir, self_info, ips, dest_dir);
    state.own_name = own_name;
    state.lang_choice = lang_choice;
    state.system_lang = system_language().borrow().clone();
    // Known before the first render when Android has already told, so it opens in its theme.
    state.system_dark = *system_dark_mode().borrow();
    state.refresh_lang();
    state.theme = theme;
    state.accent = load_accent(&state.config_dir);
    state.quick_save = load_pref(&state.config_dir, "quick_save")
        .and_then(|q| QuickSave::parse(&q))
        .unwrap_or(QuickSave::Off);
    state.send_mode = load_pref(&state.config_dir, "send_mode")
        .and_then(|m| SendMode::parse(&m))
        .unwrap_or(SendMode::Single);
    state.save_to_gallery = load_pref(&state.config_dir, "save_to_gallery").as_deref() != Some("off");
    state.sort_by_type = load_pref(&state.config_dir, "sort_by_type").as_deref() == Some("on");
    state.smaller_photos = load_pref(&state.config_dir, "smaller_photos").as_deref() == Some("on");
    state.shortcut_peer = load_pref(&state.config_dir, "shortcut_peer");
    sweep_leftovers(&state.config_dir);
    restore_save_folder(&mut state);
    state.keep_history = load_pref(&state.config_dir, "keep_history").as_deref() != Some("off");
    state.notifications = load_pref(&state.config_dir, "notifications").as_deref() != Some("off");
    state.note_style = load_pref(&state.config_dir, "note_style")
        .and_then(|s| crate::notice::NoteStyle::parse(&s))
        .unwrap_or_default();
    state.note_popup = load_pref(&state.config_dir, "note_popup").as_deref() != Some("off");
    state.pinned = load_pref(&state.config_dir, "pinned")
        .map(|keys| keys.split_whitespace().map(String::from).collect())
        .unwrap_or_default();
    state.whats_new = whats_new;
    state.developer = developer;
    state.crash_note = crash_note;
    // The walkthrough, once: on the device list, with no chat over it on a phone.
    if load_pref(&state.config_dir, "tour_seen").is_none() {
        state.tour = Some(0);
        state.open_chat = None;
    }
    // Off until the user turns it on: a device nobody is sending to need not listen, announce or
    // keep the Wi-Fi passing multicast.
    state.receiving = load_pref(&state.config_dir, "receive").as_deref() == Some("on");
    state.receive_pin = load_pref(&state.config_dir, "receive_pin").filter(|pin| !pin.trim().is_empty());
    state.receive_link = load_pref(&state.config_dir, "receive_link").as_deref() == Some("on");
    match load_pref(&state.config_dir, "checksums").as_deref() {
        Some("on") => state.tuning.checksum_mode = glidesend_core::ChecksumMode::VerifyIntegrity,
        Some("off") => state.tuning.checksum_mode = glidesend_core::ChecksumMode::Disabled,
        _ => {}
    }
    if let Some(n) = load_pref(&state.config_dir, "parallel_uploads").and_then(|n| n.parse::<usize>().ok()) {
        state.tuning.parallel_files = n.clamp(1, 6);
    }
    crate::actions::load_favorites(&mut state);
    if state.keep_history {
        crate::actions::load_history(&mut state);
    }
    crate::savefolder::keep_needed(&mut state);
    crate::drafts::init(&state.config_dir, state.keep_history);
    state
}

/// Deletes what earlier runs left half received in any folder, whether Receive is on or not.
fn sweep_leftovers(config_dir: &std::path::Path) {
    glidesend_core::leftovers::start(config_dir, crate::savefolder::folder);
    let sweeping = std::thread::spawn(glidesend_core::leftovers::sweep);
    // On Android the access to a folder picked for one request ends as the save folder is
    // restored: until then, for a moment.
    if cfg!(target_os = "android") {
        let until = Instant::now() + Duration::from_secs(1);
        while !sweeping.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// The folder picked in Settings → Save to, when it can still be used. One that cannot (a drive
/// unplugged, access taken back on Android) stays picked, so it is used again once it is back;
/// files go to the default folder meanwhile, and the user is told.
fn restore_save_folder(state: &mut AppState) {
    let Some(picked) = crate::savefolder::load(&state.config_dir) else {
        return;
    };
    if crate::savefolder::usable(&picked) {
        state.destination_dir = picked.dir.clone();
        state.save_folder = Some(picked);
        return;
    }
    state.status_banner = Some(crate::savefolder::away_text(&picked, &state.default_destination, state.lang));
    state.save_folder_away = Some(picked);
}

#[cfg(test)]
mod tests {
    use super::*;
    use glidesend_core::{FileDto, PeerDevice, ProtocolType, RegisterDto};

    /// A received file that goes on from what a broken transfer left: the receiving chat shows
    /// those bytes as there already and its speed leaves them out.
    #[test]
    fn a_received_file_that_goes_on_counts_only_new_bytes_in_its_speed() {
        let me = RegisterDto {
            alias: "me".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "mine".into(),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let mut st = AppState::new(PathBuf::from("cfg"), me, Vec::new(), PathBuf::from("dl"));
        let peer = PeerDevice {
            alias: "Lab Mac".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "abc".into(),
            ip: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 4)),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let file = FileDto {
            id: "f".into(),
            file_name: "movie.mp4".into(),
            size: 1000,
            file_type: "video/mp4".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        };
        handle_server_event(
            &mut st,
            ServerEvent::SessionStarted {
                session_id: "s".into(),
                peer,
                proven: true,
                files: vec![file],
                continues: None,
            },
        );
        handle_server_event(
            &mut st,
            ServerEvent::FileResumed { session_id: "s".into(), file_id: "f".into(), from_bytes: 400 },
        );
        let t = st.received_mut("s").expect("the received transfer");
        assert_eq!((t.carried, t.moved_bytes()), (400, 400));

        handle_server_event(
            &mut st,
            ServerEvent::FileProgress {
                session_id: "s".into(),
                file_id: "f".into(),
                file_name: "movie.mp4".into(),
                received_bytes: 700,
                total_bytes: 1000,
            },
        );
        let t = st.received_mut("s").expect("the received transfer");
        assert_eq!(t.moved_bytes(), 700);
        // 300 new bytes over a second, not 700.
        let one_second_on = t.started.expect("started") + Duration::from_secs(1);
        assert_eq!(t.speed(one_second_on).map(|s| s.round() as u64), Some(300));
    }

    /// A file that arrives in a fraction of a second shows its speed (7 MB in 0.3 s showed none
    /// until 0.5.40): the receiver's clock starts when it lets the transfer in, not at the first
    /// progress report, and a transfer that ended shows its speed however short it was. While
    /// one runs, its first 0.2 s give no figure, which would jump about.
    #[test]
    fn a_file_that_arrives_at_once_shows_its_speed() {
        let me = RegisterDto {
            alias: "me".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "mine".into(),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let mut st = AppState::new(PathBuf::from("cfg"), me, Vec::new(), PathBuf::from("dl"));
        let peer = PeerDevice {
            alias: "Lab Mac".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "abc".into(),
            ip: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 4)),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let file = FileDto {
            id: "f".into(),
            file_name: "app.apk".into(),
            size: 7_000_000,
            file_type: "application/vnd.android.package-archive".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        };
        handle_server_event(
            &mut st,
            ServerEvent::SessionStarted {
                session_id: "s".into(),
                peer,
                proven: true,
                files: vec![file],
                continues: None,
            },
        );
        let t = st.received_mut("s").expect("the received transfer");
        let started = t.started.expect("the clock starts with the session");
        t.files[0].transferred = 700_000;
        assert_eq!(t.speed(started + Duration::from_millis(100)), None);
        assert_eq!(t.speed(started + Duration::from_millis(250)).map(|s| s.round() as u64), Some(2_800_000));

        t.arrived(started + Duration::from_millis(100));
        assert_eq!(t.speed(started + Duration::from_secs(5)).map(|s| s.round() as u64), Some(70_000_000));
    }

    /// The sender breaks a transfer off after one of its two files and 400 bytes of the other:
    /// its message shows where it stopped. The sender's Retry asks for the second file again;
    /// that request, its progress and its end all land in the same message, which moves to the
    /// end of the chat, and no second message appears.
    #[test]
    fn a_retried_transfer_goes_on_in_the_message_it_stopped_in() {
        let me = RegisterDto {
            alias: "me".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "mine".into(),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let mut st = AppState::new(PathBuf::from("cfg"), me, Vec::new(), PathBuf::from("dl"));
        st.keep_history = false;
        let mac = || PeerDevice {
            alias: "Lab Mac".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "abc".into(),
            ip: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 4)),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let file = |id: &str, name: &str, size: u64| FileDto {
            id: id.into(),
            file_name: name.into(),
            size,
            file_type: "application/octet-stream".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        };
        let (notes, movie) = (file("a", "notes.pdf", 100), file("b", "movie.mp4", 1000));
        let started =
            |session: &str, files: Vec<FileDto>, continues: Option<&str>| ServerEvent::SessionStarted {
                session_id: session.into(),
                peer: mac(),
                proven: true,
                files,
                continues: continues.map(str::to_string),
            };

        handle_server_event(&mut st, started("s1", vec![notes.clone(), movie.clone()], None));
        handle_server_event(
            &mut st,
            ServerEvent::FileCompleted {
                session_id: "s1".into(),
                file_id: "a".into(),
                saved_path: "dl/notes.pdf".into(),
                already_here: false,
            },
        );
        handle_server_event(
            &mut st,
            ServerEvent::FileProgress {
                session_id: "s1".into(),
                file_id: "b".into(),
                file_name: "movie.mp4".into(),
                received_bytes: 400,
                total_bytes: 1000,
            },
        );
        handle_server_event(&mut st, ServerEvent::SessionStopped { session_id: "s1".into() });
        let stopped = st.received_mut("s1").expect("the stopped transfer");
        assert_eq!((stopped.status, stopped.moved_bytes()), (TransferStatus::Failed, 500));
        let id = stopped.id;
        // Something else arrives in the meantime.
        st.add_transfer(TransferDirection::Receiving, "abc".into(), Vec::new(), TransferStatus::Done);

        let (decision_tx, _answer) = tokio::sync::oneshot::channel();
        handle_server_event(
            &mut st,
            ServerEvent::IncomingTransferRequest {
                session_id: "s2".into(),
                peer: mac(),
                proven: true,
                files: vec![movie.clone()],
                decision_tx,
                continues: Some("s1".into()),
                room: None,
            },
        );
        assert_eq!(st.transfers.len(), 2, "a second message appeared");
        let t = st.transfers.last().expect("a transfer");
        assert_eq!((t.id, t.status), (id, TransferStatus::Asking));
        let names: Vec<&str> = t.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["notes.pdf", "movie.mp4"]);

        handle_server_event(&mut st, started("s2", vec![movie], Some("s1")));
        handle_server_event(
            &mut st,
            ServerEvent::FileResumed { session_id: "s2".into(), file_id: "b".into(), from_bytes: 400 },
        );
        let t = st.received_mut("s2").expect("the continued transfer");
        assert_eq!((t.id, t.status, t.moved_bytes(), t.carried), (id, TransferStatus::Running, 500, 500));
        handle_server_event(
            &mut st,
            ServerEvent::FileCompleted {
                session_id: "s2".into(),
                file_id: "b".into(),
                saved_path: "dl/movie.mp4".into(),
                already_here: false,
            },
        );
        assert_eq!(st.transfers.len(), 2);
        let t = st.transfers.last().expect("a transfer");
        assert_eq!((t.id, t.status, t.moved_bytes()), (id, TransferStatus::Done, 1100));
        assert!(t.files.iter().all(|f| f.finished));
    }

    fn state_with_a_receive(files: &[(&str, &str)]) -> AppState {
        let me = RegisterDto {
            alias: "me".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "mine".into(),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let mut st = AppState::new(PathBuf::from("cfg"), me, Vec::new(), PathBuf::from("dl"));
        st.keep_history = false;
        started(&mut st, "s1", files, None);
        st
    }

    /// `files` as (id, name), 100 bytes each.
    fn started(st: &mut AppState, session: &str, files: &[(&str, &str)], continues: Option<&str>) {
        let peer = PeerDevice {
            alias: "Lab Mac".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "abc".into(),
            ip: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 4)),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let files = files.iter().map(|(id, name)| FileDto {
            id: id.to_string(),
            file_name: name.to_string(),
            size: 100,
            file_type: "application/octet-stream".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        });
        handle_server_event(
            st,
            ServerEvent::SessionStarted {
                session_id: session.into(),
                peer,
                proven: true,
                files: files.collect(),
                continues: continues.map(str::to_string),
            },
        );
    }

    fn came(st: &mut AppState, session: &str, id: &str, at: &str) {
        let (session_id, file_id) = (session.to_string(), id.to_string());
        handle_server_event(
            st,
            ServerEvent::FileCompleted { session_id, file_id, saved_path: at.into(), already_here: false },
        );
    }

    /// A transfer whose files could not be saved fails and says why, however its session ends.
    #[test]
    fn a_file_that_was_not_saved_fails_its_transfer_with_the_reason() {
        for stopped in [false, true] {
            let mut st = state_with_a_receive(&[("a", "notes.pdf"), ("b", "trip/film.mp4")]);
            let session_id = "s1".to_string();
            handle_server_event(
                &mut st,
                ServerEvent::FileNotSaved {
                    session_id: session_id.clone(),
                    file_id: "b".into(),
                    file_name: "trip/film.mp4".into(),
                    reason: NotSavedReason::TooBig,
                },
            );
            assert_eq!(st.transfers[0].status, TransferStatus::Running, "its other file may still come");
            came(&mut st, "s1", "a", "dl/notes.pdf");
            handle_server_event(
                &mut st,
                if stopped {
                    ServerEvent::SessionStopped { session_id }
                } else {
                    ServerEvent::SessionCancelled { session_id }
                },
            );
            let t = &st.transfers[0];
            assert_eq!(t.status, TransferStatus::Failed);
            let error = t.error.as_deref().unwrap_or_default();
            assert!(error.contains("film.mp4") && !error.contains("trip"), "{error}");
            assert!(t.files[0].finished);
        }
    }

    /// Files move to the folder for their type while other events go on: the transfer is done
    /// once they are all there, also when it broke off and went on in a new session meanwhile.
    #[test]
    fn a_transfer_is_done_once_its_files_are_put_away() {
        let mut st = state_with_a_receive(&[("a", "a.pdf"), ("b", "b.pdf")]);
        st.transfers[0].putting_away += 1;
        came(&mut st, "s1", "a", "dl/a.pdf");
        handle_server_event(&mut st, ServerEvent::SessionStopped { session_id: "s1".into() });
        started(&mut st, "s2", &[("b", "b.pdf")], Some("s1"));
        came(&mut st, "s2", "b", "dl/b.pdf");
        assert_eq!(st.transfers.len(), 1);
        assert_eq!(st.transfers[0].status, TransferStatus::Running, "a.pdf is still on its way");

        let now = Instant::now();
        let mut put_away =
            |id: &str| file_put_away(&mut st, id, "dl/a.pdf".as_ref(), Some("Documents/a.pdf".into()), now).0;
        assert!(!put_away("b"), "not where that file was");
        assert!(put_away("a"));
        let t = &st.transfers[0];
        assert_eq!(t.status, TransferStatus::Done);
        assert_eq!(t.files[0].saved_path.as_deref(), Some("Documents/a.pdf".as_ref()));
    }

    /// A transfer that the receiver cancels stays cancelled, and a later send of the same file
    /// is a new message.
    #[test]
    fn a_cancelled_transfer_is_not_continued() {
        let me = RegisterDto {
            alias: "me".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "mine".into(),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let mut st = AppState::new(PathBuf::from("cfg"), me, Vec::new(), PathBuf::from("dl"));
        st.keep_history = false;
        let peer = PeerDevice {
            alias: "Lab Mac".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "abc".into(),
            ip: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 4)),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let movie = FileDto {
            id: "b".into(),
            file_name: "movie.mp4".into(),
            size: 1000,
            file_type: "video/mp4".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        };
        for session in ["s1", "s2"] {
            handle_server_event(
                &mut st,
                ServerEvent::SessionStarted {
                    session_id: session.into(),
                    peer: peer.clone(),
                    proven: true,
                    files: vec![movie.clone()],
                    continues: None,
                },
            );
            if session == "s1" {
                handle_server_event(&mut st, ServerEvent::SessionCancelled { session_id: "s1".into() });
            }
        }
        let statuses: Vec<TransferStatus> = st.transfers.iter().map(|t| t.status).collect();
        assert_eq!(statuses, [TransferStatus::Cancelled, TransferStatus::Running]);
    }
}
