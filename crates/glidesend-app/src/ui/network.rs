//! Reaching devices: Fast Mode, the troubleshooting help, sending to an address, the PIN.

use super::*;

/// "Nobody yet", "1 device", "3 devices".
pub(super) fn joined_text(lang: UiLang, clients: u32) -> String {
    if clients == 0 {
        lang.t("joined_text.nobody_yet").to_owned()
    } else {
        lang.plural("joined_text.devices", u64::from(clients), &[])
    }
}

/// Why Fast Mode stopped, in words.
pub(super) fn fast_stop_text(lang: UiLang, reason: StopReason) -> String {
    let key = match reason {
        StopReason::Permission => "fast_stop_text.fast_mode_needs_the_nearby_devices",
        StopReason::WifiOff => "fast_stop_text.turn_wi_fi_on_first_it",
        StopReason::Unsupported => "fast_stop_text.this_device_doesnt_support_wi_fi",
        StopReason::Busy => "fast_stop_text.wi_fi_direct_is_busy_another",
        StopReason::NoGroup => "fast_stop_text.the_network_didnt_open_try_again",
        StopReason::Error(code) => {
            return lang
                .format("fast_stop_text.fast_mode_couldnt_start_error_code", &[("code", code.to_string())]);
        }
        StopReason::Lost => "fast_stop_text.the_network_closed_wi_fi_or",
        StopReason::Idle => "fast_stop_text.fast_mode_turned_off_after_10",
    };
    tr(lang, key).to_string()
}

/// The running Fast Mode on the Devices page (Android): its network, and Stop.
#[component]
pub(super) fn FastModeCard(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let fast = st.fast_mode.clone();
    drop(st);
    let (title, line, on) = match &fast {
        FastMode::Starting => (tr(lang, "fast_mode_card.fast_mode_is_starting"), String::new(), false),
        FastMode::On(net) => {
            // The name and the password are in the dialog; the line keeps what changes.
            let mut parts: Vec<String> = net.band_label().map(str::to_string).into_iter().collect();
            parts.push(joined_text(lang, net.clients));
            (tr(lang, "fast_mode_card.fast_mode_is_on"), parts.join(" · "), true)
        }
        _ => return rsx! {},
    };
    rsx! {
        div { class: "card fast-card",
            Icon { name: Ic::FastMode, size: 24 }
            div { class: "fast-card-body",
                div { class: "fast-card-title", "{title}" }
                if !line.is_empty() {
                    div { class: "muted fast-card-line", dir: "auto", "{line}" }
                }
            }
            if on {
                button { class: "text-btn", onclick: move |_| open.set(true), {tr(lang, "fast_mode_card.code")} }
            }
            button {
                class: "text-btn",
                onclick: move |_| crate::fastmode::send(FastInput::Stop),
                {tr(lang, "common.stop")}
            }
        }
    }
}

/// Why joining a scanned network stopped, in words.
pub(super) fn join_error_text(lang: UiLang, error: JoinError) -> String {
    let key = match error {
        JoinError::Permission => "join_error_text.joining_needs_the_nearby_devices_permission",
        JoinError::WifiOff => "fast_stop_text.turn_wi_fi_on_first_it",
        JoinError::Unsupported => "join_error_text.joining_by_code_needs_android_10",
        JoinError::Busy => "join_error_text.wi_fi_direct_is_busy_right",
        JoinError::NotFound => "join_error_text.couldnt_find_the_other_phones_network",
        JoinError::Lost => "join_error_text.the_other_phones_network_closed",
        JoinError::Error(code) => {
            return lang.format(
                "join_error_text.couldnt_join_the_network_error_code",
                &[("code", code.to_string())],
            );
        }
    };
    tr(lang, key).to_string()
}

/// Joining another phone's Fast Mode network from its scanned code, on the Devices page.
#[component]
pub(super) fn FastJoinCard(app_state: Signal<AppState>, mut scan_open: Signal<bool>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let join = st.fast_join.clone();
    drop(st);
    let (title, line, failed) = match &join {
        FastJoin::Joining { ssid } => {
            (tr(lang, "fast_join_card.joining_the_other_phone"), ssid.clone(), false)
        }
        FastJoin::Joined { ssid, .. } => {
            (tr(lang, "fast_join_card.connected_to_the_other_phones_fast"), ssid.clone(), false)
        }
        FastJoin::Failed(error) => {
            (tr(lang, "fast_join_card.couldnt_connect"), join_error_text(lang, *error), true)
        }
        FastJoin::Off => return rsx! {},
    };
    rsx! {
        div { class: if failed { "card fast-card failed" } else { "card fast-card" },
            Icon { name: if failed { Ic::Error } else { Ic::FastMode }, size: 24 }
            div { class: "fast-card-body",
                div { class: "fast-card-title", "{title}" }
                div { class: if failed { "muted fast-card-why" } else { "muted fast-card-line" }, dir: "auto", "{line}" }
            }
            if failed {
                button {
                    class: "text-btn",
                    onclick: move |_| {
                        crate::fastmode::send(FastInput::Leave);
                        scan_open.set(true);
                    },
                    {tr(lang, "fast_join_card.scan_again")}
                }
                button {
                    class: "icon-btn",
                    title: tr(lang, "fast_join_card.dismiss"),
                    onclick: move |_| crate::fastmode::send(FastInput::Leave),
                    Icon { name: Ic::Close, size: 20 }
                }
            } else {
                button {
                    class: "text-btn",
                    onclick: move |_| crate::fastmode::send(FastInput::Leave),
                    {tr(lang, "fast_join_card.leave")}
                }
            }
        }
    }
}

/// How long to look for the app on the phone whose network was joined from its code.
pub(super) const FIND_HOST_FOR: Duration = Duration::from_secs(20);

/// Finds GlideSend on the phone whose Fast Mode network this one joined from its code, tells it
/// about this device, and opens it as a tap would: files waiting go to it at once. Android
/// reports the join before this phone has its address there, so the phone is asked every second
/// for a while. GlideSend listens on the next port when another app holds the standard one.
pub fn find_fast_mode_host(mut app_state: Signal<AppState>, address: Ipv4Addr) {
    let (tuning, identity, me, lang) = {
        let st = app_state.read();
        (st.tuning.clone(), st.tls_identity.clone(), st.self_info.clone(), st.lang)
    };
    let Ok(client) = GlideSendClient::new(tuning, identity) else {
        return;
    };
    crate::actions::spawn_detached(async move {
        let started = Instant::now();
        let ip = IpAddr::V4(address);
        while started.elapsed() < FIND_HOST_FOR {
            let still_joined =
                matches!(&app_state.peek().fast_join, FastJoin::Joined { host, .. } if *host == address);
            if !still_joined {
                return;
            }
            let wait = Duration::from_secs(2);
            let (standard, next) =
                tokio::join!(client.probe(ip, DEFAULT_PORT, wait), client.probe(ip, DEFAULT_PORT + 1, wait));
            if let Some(peer) = standard.or(next) {
                let key = peer.fingerprint.clone();
                eprintln!(
                    "glidesend fast join: GlideSend found there after {} ms",
                    started.elapsed().as_millis()
                );
                client.register_with(&peer, &me, Duration::from_secs(2)).await;
                {
                    let mut st = app_state.write();
                    st.probed(peer);
                    st.link_up(&key, false);
                    crate::actions::save_history(&st);
                }
                tap_device(app_state, key);
                return;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        app_state.write().status_banner =
            Some(tr(lang, "find_fast_mode_host.joined_the_other_phones_network_but").to_string());
    });
}

/// Fast Mode, as in SHAREit. On Android this phone either opens its own Wi-Fi network and shows
/// its code (a QR code, the name and the password), or scans another phone's code and joins its
/// network; on a computer it says how to join a phone's.
#[component]
pub(super) fn FastModeDialog(
    app_state: Signal<AppState>,
    mut open: Signal<bool>,
    mut scan_open: Signal<bool>,
) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let fast = st.fast_mode.clone();
    let joined_here = on_fast_mode_network(&st.local_ips);
    drop(st);

    let intro = tr(lang, "fast_mode_dialog.one_device_opens_its_own_wi");
    let join_intro = tr(lang, "fast_mode_dialog.an_android_phone_or_tablet_with");

    if !hosts_fast_mode() {
        return rsx! {
            div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
                div { class: "dialog fast-dialog", onclick: move |ev| ev.stop_propagation(),
                    div { class: "dialog-title", {tr(lang, "common.fast_mode")} }
                    div { class: "muted", {join_intro} }
                    ol { class: "fast-steps",
                        li { {tr(lang, "fast_mode_dialog.on_the_phone_or_tablet_open")} }
                        li { {tr(lang, "fast_mode_dialog.here_open_the_wi_fi_menu")} }
                        li { {tr(lang, "fast_mode_dialog.type_the_password_it_shows")} }
                    }
                    div { class: "muted",
                        {tr(lang, "fast_mode_dialog.glidesend_finds_it_by_itself_once")}
                    }
                    if joined_here {
                        div { class: "notice fast-joined",
                            Icon { name: Ic::CheckCircle, size: 20 }
                            span { {tr(lang, "fast_mode_dialog.this_computer_is_on_a_fast")} }
                        }
                    }
                    div { class: "dialog-actions",
                        button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.ok")} }
                    }
                }
            }
        };
    }

    let pass_for_copy = match &fast {
        FastMode::On(net) => Some(net.passphrase.clone()),
        _ => None,
    };
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog fast-dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "common.fast_mode")} }
                match &fast {
                    FastMode::On(net) => {
                        let qr = crate::fastmode::qr_svg(&net.join_code()).unwrap_or_default();
                        let band = net.band_label();
                        let joined = joined_text(lang, net.clients);
                        rsx! {
                            div { class: "fast-qr", role: "img", dangerous_inner_html: "{qr}" }
                            div { class: "info-grid fast-info",
                                span { {tr(lang, "fast_mode_dialog.network")} }
                                span { class: "selectable", dir: "ltr", "{net.ssid}" }
                                span { {tr(lang, "fast_mode_dialog.password")} }
                                span { class: "selectable fast-pass", dir: "ltr", "{net.passphrase}" }
                                if let Some(b) = band {
                                    span { {tr(lang, "fast_mode_dialog.band")} }
                                    span { dir: "ltr", "{b}" }
                                }
                                span { {tr(lang, "fast_mode_dialog.joined")} }
                                span { "{joined}" }
                            }
                            div { class: "muted",
                                {tr(lang, "fast_mode_dialog.while_it_is_on_this_devices")}
                            }
                            if band == Some("2.4 GHz") {
                                div { class: "muted",
                                    {tr(lang, "fast_mode_dialog.5_ghz_wasnt_available_right_now")}
                                }
                            }
                            div { class: "muted",
                                {tr(lang, "fast_mode_dialog.another_phone_with_glidesend_tap_scan")}
                            }
                        }
                    }
                    FastMode::Starting => rsx! {
                        div { class: "muted",
                            {tr(lang, "fast_mode_dialog.opening_the_network_if_android_asks")}
                        }
                    },
                    FastMode::Off | FastMode::Stopped(_) => {
                        let stopped = match &fast {
                            FastMode::Stopped(reason) => Some((fast_stop_text(lang, *reason), *reason != StopReason::Idle)),
                            _ => None,
                        };
                        rsx! {
                            div { class: "muted", {intro} }
                            if let Some((why, failed)) = stopped {
                                div { class: if failed { "notice error" } else { "notice" },
                                    Icon { name: if failed { Ic::Error } else { Ic::Info }, size: 20 }
                                    span { "{why}" }
                                }
                            }
                            div { class: "fast-choices",
                                button {
                                    class: "fast-choice",
                                    onclick: move |_| {
                                        // Showing the code means receiving from the device that scans it.
                                        crate::actions::set_receiving(app_state, true);
                                        crate::fastmode::send(FastInput::Start);
                                    },
                                    Icon { name: Ic::QrCode, size: 32 }
                                    span { class: "fast-choice-text",
                                        span { class: "fast-choice-title", {tr(lang, "fast_mode_dialog.show_code")} }
                                        span { class: "muted",
                                            {tr(lang, "fast_mode_dialog.this_device_opens_its_network_the")}
                                        }
                                    }
                                }
                                button {
                                    class: "fast-choice",
                                    onclick: move |_| {
                                        open.set(false);
                                        scan_open.set(true);
                                    },
                                    Icon { name: Ic::Scan, size: 32 }
                                    span { class: "fast-choice-text",
                                        span { class: "fast-choice-title", {tr(lang, "common.scan_code")} }
                                        span { class: "muted",
                                            {tr(lang, "fast_mode_dialog.scan_the_code_on_the_other")}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "dialog-actions",
                    if let Some(pass) = pass_for_copy {
                        button {
                            class: "text-btn",
                            onclick: move |_| copy_message(app_state, &pass),
                            {tr(lang, "fast_mode_dialog.copy_password")}
                        }
                        span { class: "grow" }
                    }
                    if fast.is_running() {
                        button {
                            class: "text-btn",
                            onclick: move |_| crate::fastmode::send(FastInput::Stop),
                            {tr(lang, "common.stop")}
                        }
                        button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "fast_mode_dialog.done")} }
                    } else {
                        button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.close")} }
                    }
                }
            }
        }
    }
}

/// Why devices may not find each other, and what to try (LocalSend's "Troubleshoot").
#[component]
pub(super) fn TroubleshootDialog(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let port = st.self_info.port;
    let addresses: Vec<String> = st.local_ips.iter().map(|ip| format!("{ip}:{port}")).collect();
    let receiving = st.receiving;
    drop(st);
    // Receive is off on a new install, and a device with it off cannot be seen.
    let hint = |title: &str| match title {
        "troubleshoot_dialog.other_device_hidden_title" => {
            Some(tr(lang, "device_list.turn_on_receive_there"))
        }
        "troubleshoot_dialog.this_device_hidden_title" if !receiving => {
            Some(tr(lang, "device_list.receive_is_off_so_others_cannot"))
        }
        _ => None,
    };
    let tips: [(&str, &str); 4] = [
        ("troubleshoot_dialog.other_device_hidden_title", "troubleshoot_dialog.other_device_hidden_body"),
        ("troubleshoot_dialog.this_device_hidden_title", "troubleshoot_dialog.this_device_hidden_body"),
        ("troubleshoot_dialog.sending_fails_title", "troubleshoot_dialog.sending_fails_body"),
        ("troubleshoot_dialog.port_taken_title", "troubleshoot_dialog.port_taken_body"),
    ];
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog apps-dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "common.troubleshoot")} }
                div { class: "apps-list troubleshoot",
                    for (title, body) in tips {
                        div { key: "{title}", class: "tip",
                            div { class: "tip-title", {tr(lang, title)} }
                            if let Some(hint) = hint(title) {
                                div { class: "tip-body strong", {hint} }
                            }
                            div { class: "tip-body", {tr(lang, body)} }
                        }
                    }
                    div { class: "tip",
                        div { class: "tip-title", {tr(lang, "troubleshoot_dialog.this_devices_addresses")} }
                        if addresses.is_empty() {
                            div { class: "tip-body", {tr(lang, "troubleshoot_dialog.not_connected_to_a_network")} }
                        }
                        for a in addresses {
                            div { key: "{a}", class: "tip-body selectable", dir: "ltr", "{a}" }
                        }
                    }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.close")} }
                }
            }
        }
    }
}

/// An address or port as typed, for the parser: an Arabic keyboard writes "١٩٢٫١٦٨" for "192.168".
pub(super) fn typed_number(text: &str) -> String {
    glidesend_core::latin_digits(text.trim()).replace('٫', ".")
}

/// The address and port in `text` when it holds both, as another device's Troubleshoot page shows
/// them: "192.168.1.20:53317", or "[fe80::1]:53317".
pub(super) fn typed_address_and_port(text: &str) -> Option<(IpAddr, u16)> {
    typed_number(text).parse::<std::net::SocketAddr>().ok().map(|a| (a.ip(), a.port()))
}

#[component]
pub(super) fn AddressDialog(mut app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let mut ip_draft = use_signal(String::new);
    let mut port_draft = use_signal(|| DEFAULT_PORT.to_string());
    // Counts the pastes that were split over the two fields: each makes the fields anew, with
    // their part in them.
    let mut split = use_signal(|| 0_u32);
    let mut status = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let lang = app_state.read().lang;
    // The button, or Enter in either field.
    let confirm = move || {
        if busy() {
            return;
        }
        spawn(async move {
            // A port written after the address is the one meant.
            let both = typed_address_and_port(&ip_draft.read()).or_else(|| {
                let ip = typed_number(&ip_draft.read()).parse().ok()?;
                Some((ip, typed_number(&port_draft.read()).parse().ok()?))
            });
            let Some((ip, port)) = both else {
                status.set(Some(tr(lang, "address_dialog.that_address_is_not_valid").to_string()));
                return;
            };
            let (tuning, identity) = {
                let st = app_state.read();
                (st.tuning.clone(), st.tls_identity.clone())
            };
            let Ok(client) = GlideSendClient::new(tuning, identity) else {
                return;
            };
            busy.set(true);
            status.set(Some(tr(lang, "address_dialog.contacting_the_device").to_string()));
            let found = client.probe(ip, port, Duration::from_secs(3)).await;
            busy.set(false);
            match found {
                Some(peer) => {
                    let key = peer.fingerprint.clone();
                    app_state.write().probed(peer);
                    open.set(false);
                    // As in LocalSend: files waiting go to this device at once.
                    tap_device(app_state, key);
                }
                None => status
                    .set(Some(tr(lang, "address_dialog.no_device_answered_at_that_address").to_string())),
            }
        });
    };

    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "address_dialog.manual_sending")} }
                div { class: "field-row", dir: "ltr",
                    input {
                        key: "ip-{split}",
                        class: "filled-field grow",
                        placeholder: "IP (192.168.1.20)",
                        "aria-label": "IP",
                        autocapitalize: "off",
                        spellcheck: "false",
                        onkeydown: move |ev| {
                            if ev.key() == Key::Enter {
                                confirm();
                            }
                        },
                        initial_value: ip_draft.peek().clone(),
                        oninput: move |ev| {
                            let before = ip_draft.peek().chars().count();
                            ip_draft.set(ev.value());
                            // Pasted whole, the port goes to its own field. While it is being
                            // typed, "192.168.1.20:5" is not finished yet.
                            if ev.value().chars().count() > before + 1 {
                                if let Some((ip, port)) = typed_address_and_port(&ev.value()) {
                                    ip_draft.set(ip.to_string());
                                    port_draft.set(port.to_string());
                                    split += 1;
                                }
                            }
                        },
                        onmounted: move |ev| async move {
                            // Enter still sends after the paste.
                            if *split.peek() > 0 {
                                let _ = ev.set_focus(true).await;
                            }
                        },
                    }
                    input {
                        key: "port-{split}",
                        class: "filled-field port",
                        inputmode: "numeric",
                        "aria-label": tr(lang, "settings_tab.port"),
                        onkeydown: move |ev| {
                            if ev.key() == Key::Enter {
                                confirm();
                            }
                        },
                        initial_value: port_draft.peek().clone(),
                        oninput: move |ev| port_draft.set(ev.value()),
                    }
                }
                if let Some(msg) = status() {
                    div { class: "muted", role: "status", "{msg}" }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.cancel")} }
                    button {
                        class: "text-btn",
                        disabled: busy(),
                        onclick: move |_| confirm(),
                        {tr(lang, "common.confirm")}
                    }
                }
            }
        }
    }
}

/// Probes the local /24 networks for LocalSend devices (works where multicast is blocked,
/// e.g. phone hotspots) and adds every device as soon as it answers. Asked for while a scan
/// runs (the network changed meanwhile), it scans again when that one ends.
pub fn start_network_scan(mut app_state: Signal<AppState>) {
    if app_state.peek().scanning {
        app_state.write().rescan_wanted = true;
        return;
    }
    crate::battery::count(crate::battery::Job::Scan);
    // Devices listen on LocalSend's standard port. Our own port can differ (53318… when another
    // app holds 53317), so it must not be used as the port to probe.
    let port = DEFAULT_PORT;
    let (tuning, identity, me) = {
        let st = app_state.read();
        (st.tuning.clone(), st.tls_identity.clone(), st.self_info.clone())
    };
    let Ok(client) = GlideSendClient::new(tuning, identity) else {
        return;
    };
    {
        let mut st = app_state.write();
        st.scanning = true;
        st.scanned_at = crate::state::unix_now();
    }
    ask_absent_favorites(app_state, client.clone(), me.clone());
    // Detached: a scan cut short with its screen would leave `scanning` set for good.
    crate::actions::spawn_detached(async move {
        let mut found = std::pin::pin!(scan_local_subnets(client.clone(), port, me.fingerprint.clone()));
        while let Some(peer) = found.next().await {
            // Tell the device about this one too, as LocalSend's HTTP discovery does: where
            // multicast does not get through (hotspots, Fast Mode) it would not list us otherwise.
            // Not while receiving is off: it would list a device it cannot reach.
            if app_state.peek().receiving {
                let (client, me, to) = (client.clone(), me.clone(), peer.clone());
                tokio::spawn(async move {
                    client.register_with(&to, &me, Duration::from_secs(2)).await;
                });
            }
            app_state.write().probed(peer);
        }
        let again = {
            let mut st = app_state.write();
            st.scanning = false;
            std::mem::take(&mut st.rescan_wanted)
        };
        if again {
            start_network_scan(app_state);
        }
    });
}

/// Asks the favorites that are not on the network whether they are at their last address. The
/// scan covers this device's own networks only, so a favorite on another one or behind a VPN
/// would show as away until something was sent to it. Once per scan, not again and again.
fn ask_absent_favorites(
    mut app_state: Signal<AppState>,
    client: GlideSendClient,
    me: glidesend_core::RegisterDto,
) {
    let absent = app_state.peek().absent_favorites();
    if absent.is_empty() {
        return;
    }
    crate::battery::count_n(crate::battery::Job::Probe, absent.len() as u64);
    crate::actions::spawn_detached(async move {
        let asks = absent.iter().map(|p| client.probe(p.ip, p.port, crate::PRESENCE_WAIT));
        let answers = futures_util::future::join_all(asks).await;
        for (favorite, answer) in absent.iter().zip(answers) {
            // On this network the same address may belong to someone else.
            let Some(peer) = answer.filter(|p| p.fingerprint == favorite.fingerprint) else {
                continue;
            };
            if app_state.peek().receiving {
                let (client, me, to) = (client.clone(), me.clone(), peer.clone());
                tokio::spawn(async move {
                    client.register_with(&to, &me, Duration::from_secs(2)).await;
                });
            }
            app_state.write().probed(peer);
        }
    });
}

#[component]
pub(super) fn PinDialog(mut app_state: Signal<AppState>) -> Element {
    let mut pin_input = use_signal(String::new);
    let st = app_state.read();
    let lang = st.lang;
    let Some(id) = st.pin_for else {
        return rsx! {};
    };
    let peer_alias = st.transfer(id).map(|t| st.alias_of(&t.peer)).unwrap_or_default();
    let wrong = st.transfer(id).is_some_and(|t| t.pin_wrong);
    drop(st);
    let asks = lang.format("pin_dialog.peer_alias_requires_a_pin", &[("peer_alias", peer_alias)]);
    let mut confirm = move || {
        let code = pin_input.read().trim().to_string();
        if !code.is_empty() {
            app_state.write().next_pin();
            pin_input.set(String::new());
            send_again(app_state, id, Some(code));
        }
    };

    rsx! {
        div { class: "scrim",
            div { class: "dialog", role: "dialog", "aria-modal": "true", "aria-label": "PIN",
                div { class: "dialog-title", "PIN" }
                div { class: "muted", "{asks}" }
                if wrong {
                    div { class: "field-error", role: "alert", {tr(lang, "pin_dialog.wrong_pin")} }
                }
                input {
                    class: "filled-field",
                    r#type: "password",
                    "aria-label": "{asks}",
                    oninput: move |ev| pin_input.set(ev.value()),
                    onkeydown: move |ev| {
                        if ev.key() == Key::Enter {
                            confirm();
                        }
                    },
                    onmounted: move |ev| async move {
                        let _ = ev.set_focus(true).await;
                    },
                }
                div { class: "dialog-actions",
                    button {
                        class: "text-btn",
                        "data-back": "2",
                        onclick: move |_| {
                            crate::actions::close_pin_window(app_state);
                            pin_input.set(String::new());
                        },
                        {tr(lang, "common.cancel")}
                    }
                    button {
                        class: "text-btn",
                        onclick: move |_| confirm(),
                        {tr(lang, "common.confirm")}
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------
