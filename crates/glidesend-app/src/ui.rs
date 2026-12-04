use dioxus::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

use crate::platform::{
    pick_media_or_files_zero_copy, save_persisted_alias, set_transfer_service_active,
};
use crate::state::{ActiveTab, AppState, TransferItemProgress, UiLang};
use futures_util::StreamExt;
use glidesend_core::{
    scan_local_subnets, ChecksumMode, FileSource, IncomingSessionDecision, PeerDevice,
    QueuedFile, GlideSendClient, GlideSendError, UploadProgressEvent,
};

#[component]
pub fn AppShell(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    let is_ar = st.lang == UiLang::Ar;
    let dir = if is_ar { "rtl" } else { "ltr" };
    let current_tab = st.tab;
    let alias = st.self_info.alias.clone();
    let port = st.self_info.port;
    let banner = st.status_banner.clone();
    drop(st);

    rsx! {
        div { class: "app-shell", dir: "{dir}",
            header { class: "top-bar",
                div { class: "brand",
                    h2 { "GlideSend" }
                    span { class: "badge", "Zero-Copy Rust v2.1" }
                }
                div { class: "btn-row",
                    span { class: "muted", "{alias} · :{port}" }
                    button {
                        class: "btn",
                        onclick: move |_| {
                            let mut s = app_state.write();
                            s.lang = match s.lang {
                                UiLang::Ar => UiLang::En,
                                UiLang::En => UiLang::Ar,
                            };
                        },
                        if is_ar { "EN" } else { "عربي" }
                    }
                }
            }

            if let Some(msg) = banner {
                div { class: "card",
                    div { class: "list-item",
                        span { "{msg}" }
                        button {
                            class: "btn",
                            onclick: move |_| app_state.write().status_banner = None,
                            if is_ar { "إغلاق" } else { "Dismiss" }
                        }
                    }
                }
            }

            PinRetryModal { app_state }
            IncomingPromptModal { app_state }

            match current_tab {
                ActiveTab::Receive => rsx! { ReceiveView { app_state } },
                ActiveTab::Send => rsx! { SendView { app_state } },
                ActiveTab::WebShare => rsx! { WebShareView { app_state } },
                ActiveTab::Settings => rsx! { SettingsView { app_state } },
            }

            ProgressPanel { app_state }

            nav { class: "bottom-nav",
                button {
                    class: if current_tab == ActiveTab::Send { "tab-btn active" } else { "tab-btn" },
                    onclick: move |_| app_state.write().tab = ActiveTab::Send,
                    if is_ar { "إرسال فوري" } else { "Send" }
                }
                button {
                    class: if current_tab == ActiveTab::Receive { "tab-btn active" } else { "tab-btn" },
                    onclick: move |_| app_state.write().tab = ActiveTab::Receive,
                    if is_ar { "استلام" } else { "Receive" }
                }
                button {
                    class: if current_tab == ActiveTab::WebShare { "tab-btn active" } else { "tab-btn" },
                    onclick: move |_| app_state.write().tab = ActiveTab::WebShare,
                    if is_ar { "مشاركة متصفح" } else { "Web Share" }
                }
                button {
                    class: if current_tab == ActiveTab::Settings { "tab-btn active" } else { "tab-btn" },
                    onclick: move |_| app_state.write().tab = ActiveTab::Settings,
                    if is_ar { "الإعدادات" } else { "Settings" }
                }
            }
        }
    }
}

#[component]
fn PinRetryModal(mut app_state: Signal<AppState>) -> Element {
    let mut pin_input = use_signal(String::new);
    let st = app_state.read();
    let is_ar = st.lang == UiLang::Ar;
    let Some(peer) = st.pin_retry_peer.clone() else {
        return rsx! {};
    };
    let peer_alias = peer.alias.clone();
    drop(st);

    rsx! {
        div { class: "card",
            h3 { class: "card-title",
                if is_ar {
                    "الجهاز {peer_alias} يطلب رمز PIN للاستلام"
                } else {
                    "{peer_alias} requires a PIN"
                }
            }
            div { class: "btn-row",
                input {
                    class: "btn",
                    style: "flex: 1;",
                    r#type: "password",
                    placeholder: "PIN",
                    value: "{pin_input}",
                    oninput: move |ev| pin_input.set(ev.value()),
                }
                button {
                    class: "btn btn-primary",
                    onclick: move |_| {
                        let code = pin_input.read().trim().to_string();
                        if !code.is_empty() {
                            app_state.write().pin_retry_peer = None;
                            pin_input.set(String::new());
                            let target = peer.clone();
                            spawn(async move {
                                dispatch_send_to_peer(app_state, target, Some(code)).await;
                            });
                        }
                    },
                    if is_ar { "إعادة الإرسال" } else { "Retry Send" }
                }
                button {
                    class: "btn btn-danger",
                    onclick: move |_| {
                        app_state.write().pin_retry_peer = None;
                        pin_input.set(String::new());
                    },
                    if is_ar { "إلغاء" } else { "Cancel" }
                }
            }
        }
    }
}

#[component]
fn IncomingPromptModal(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    let is_ar = st.lang == UiLang::Ar;
    let Some(prompt) = st.pending_prompt.as_ref() else {
        return rsx! {};
    };
    let short_sid: String = prompt.session_id.chars().take(8).collect();
    let peer_alias = prompt.peer_alias.clone();
    let files = prompt.files.clone();
    drop(st);

    rsx! {
        div { class: "card",
            h3 { class: "card-title",
                if is_ar {
                    "طلب استلام من {peer_alias} (#{short_sid})"
                } else {
                    "Incoming from {peer_alias} (#{short_sid})"
                }
            }
            for f in files {
                div { class: "list-item",
                    span { "{f.file_name}" }
                    span { class: "muted", "{format_mb(f.size)}" }
                }
            }
            div { class: "btn-row",
                button {
                    class: "btn btn-primary",
                    onclick: move |_| {
                        if let Some(mut p) = app_state.write().pending_prompt.take() {
                            if let Some(tx) = p.decision_tx.take() {
                                set_transfer_service_active(true);
                                let _ = tx.send(IncomingSessionDecision::AcceptAll);
                            }
                        }
                    },
                    if is_ar { "قبول الكل" } else { "Accept All" }
                }
                button {
                    class: "btn btn-danger",
                    onclick: move |_| {
                        if let Some(mut p) = app_state.write().pending_prompt.take() {
                            if let Some(tx) = p.decision_tx.take() {
                                let _ = tx.send(IncomingSessionDecision::Reject);
                            }
                        }
                    },
                    if is_ar { "رفض" } else { "Decline" }
                }
            }
        }
    }
}

#[component]
fn SendView(mut app_state: Signal<AppState>) -> Element {
    let mut text_draft = use_signal(String::new);
    let st = app_state.read();
    let is_ar = st.lang == UiLang::Ar;
    let queue = st.queue.clone();
    let peers: Vec<PeerDevice> = st.peers.values().cloned().collect();
    let scanning = st.scanning;
    let total_bytes: u64 = queue.iter().map(|q| q.source.size()).sum();
    let placeholder_txt = if is_ar {
        "أو اكتب نصاً أو رابطاً لإرساله فوراً..."
    } else {
        "Or type text / link to send..."
    };
    drop(st);

    rsx! {
        div { class: "card",
            h3 { class: "card-title",
                if is_ar {
                    "1. اختيار الصور والفيديوهات والملفات (بدون نسخ للكاش)"
                } else {
                    "1. Pick Media & Files (Zero-Copy Instant Queue)"
                }
            }
            div { class: "btn-row",
                button {
                    class: "btn btn-primary",
                    onclick: move |_| async move {
                        let items = pick_media_or_files_zero_copy().await;
                        if !items.is_empty() {
                            app_state.write().queue.extend(items);
                        }
                    },
                    if is_ar {
                        "اختيار صور / فيديوهات / ملفات فوري"
                    } else {
                        "Pick Gallery Media / Files"
                    }
                }
                if !queue.is_empty() {
                    button {
                        class: "btn btn-danger",
                        onclick: move |_| app_state.write().queue.clear(),
                        if is_ar { "مسح القائمة" } else { "Clear Queue" }
                    }
                }
            }

            div { class: "btn-row", style: "margin-top: 12px;",
                input {
                    class: "btn",
                    style: "flex: 1;",
                    placeholder: "{placeholder_txt}",
                    value: "{text_draft}",
                    oninput: move |ev| text_draft.set(ev.value()),
                }
                button {
                    class: "btn",
                    onclick: move |_| {
                        let txt = text_draft.read().trim().to_string();
                        if !txt.is_empty() {
                            let src = FileSource::from_text_message(txt);
                            app_state.write().queue.push(QueuedFile::new(src));
                            text_draft.set(String::new());
                        }
                    },
                    if is_ar { "إضافة نص" } else { "Add Text" }
                }
            }

            if !queue.is_empty() {
                p { class: "muted", style: "margin: 12px 0 8px;",
                    if is_ar {
                        "العناصر المختارة: {queue.len()} · الإجمالي: {format_mb(total_bytes)}"
                    } else {
                        "Queued items: {queue.len()} · Total: {format_mb(total_bytes)}"
                    }
                }
                for item in queue {
                    QueuedFileRow { key: "{item.id}", app_state, item }
                }
            }
        }

        div { class: "card",
            div { style: "display:flex;justify-content:space-between;align-items:center;gap:8px;",
                h3 { class: "card-title",
                    if is_ar {
                        "2. الأجهزة المتاحة على نفس الشبكة (LocalSend v2.1)"
                    } else {
                        "2. Nearby Devices on LAN (LocalSend v2.1)"
                    }
                }
                button {
                    class: "btn",
                    disabled: scanning,
                    onclick: move |_| start_network_scan(app_state),
                    if scanning {
                        if is_ar { "جاري البحث..." } else { "Scanning..." }
                    } else if is_ar {
                        "بحث في الشبكة"
                    } else {
                        "Scan network"
                    }
                }
            }
            if peers.is_empty() {
                p { class: "muted",
                    if is_ar {
                        "جاري البحث عبر Multicast ومسح الشبكة المحلية..."
                    } else {
                        "Searching via multicast and a local network scan..."
                    }
                }
            } else {
                for peer in peers {
                    PeerDeviceRow { key: "{peer.fingerprint}", app_state, peer, is_ar }
                }
            }
        }
    }
}

/// Probes the local /24 networks for LocalSend devices (works where multicast is blocked,
/// e.g. phone hotspots) and adds every device as soon as it answers.
fn start_network_scan(mut app_state: Signal<AppState>) {
    let (tuning, identity, port, own_fp) = {
        let st = app_state.read();
        (
            st.tuning.clone(),
            st.tls_identity.clone(),
            st.self_info.port,
            st.self_info.fingerprint.clone(),
        )
    };
    let Ok(client) = GlideSendClient::new(tuning, identity) else {
        return;
    };
    app_state.write().scanning = true;
    spawn(async move {
        let mut found = std::pin::pin!(scan_local_subnets(client, port, own_fp));
        while let Some(peer) = found.next().await {
            app_state.write().peers.insert(peer.fingerprint.clone(), peer);
        }
        app_state.write().scanning = false;
    });
}

async fn dispatch_send_to_peer(
    mut app_state: Signal<AppState>,
    peer: PeerDevice,
    pin: Option<String>,
) {
    let (self_info, tuning, identity, files) = {
        let mut st = app_state.write();
        if st.queue.is_empty() {
            st.status_banner = Some(match st.lang {
                UiLang::Ar => "اختر ملفاً أو فيديو أولاً قبل الإرسال".to_string(),
                UiLang::En => "Select at least one file before sending".to_string(),
            });
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        st.active_cancel = Some(cancel);
        (
            st.self_info.clone(),
            st.tuning.clone(),
            st.tls_identity.clone(),
            st.queue.clone(),
        )
    };

    let Ok(client) = GlideSendClient::new(tuning, identity) else {
        return;
    };

    set_transfer_service_active(true);

    let cancel_flag = app_state
        .read()
        .active_cancel
        .clone()
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));

    let (prog_tx, mut prog_rx) = mpsc::unbounded_channel();
    spawn(async move {
        while let Some(ev) = prog_rx.recv().await {
            let mut st = app_state.write();
            match ev {
                UploadProgressEvent::FileStarted { file_id, file_name, total_bytes } => {
                    st.progress.insert(
                        file_id,
                        TransferItemProgress {
                            file_name,
                            transferred_bytes: 0,
                            total_bytes,
                            finished: false,
                        },
                    );
                }
                UploadProgressEvent::FileProgress { file_id, sent_bytes, total_bytes } => {
                    if let Some(entry) = st.progress.get_mut(&file_id) {
                        entry.transferred_bytes = sent_bytes;
                        entry.total_bytes = total_bytes;
                    }
                }
                UploadProgressEvent::FileFinished { file_id } => {
                    if let Some(entry) = st.progress.get_mut(&file_id) {
                        entry.transferred_bytes = entry.total_bytes;
                        entry.finished = true;
                    }
                }
                UploadProgressEvent::SessionFinished => {
                    st.status_banner = Some(match st.lang {
                        UiLang::Ar => "تم إرسال جميع الملفات بنجاح!".to_string(),
                        UiLang::En => "All files transferred!".to_string(),
                    });
                }
                _ => {}
            }
        }
    });

    let send_res = client
        .send_files(&self_info, &peer, files, pin.as_deref(), cancel_flag, Some(prog_tx))
        .await;

    set_transfer_service_active(false);

    match send_res {
        Ok(()) => {}
        Err(GlideSendError::PinRequired) => {
            app_state.write().pin_retry_peer = Some(peer);
        }
        Err(err) => {
            app_state.write().status_banner = Some(format!("{err}"));
        }
    }
}

#[component]
fn ReceiveView(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    let is_ar = st.lang == UiLang::Ar;
    let alias = st.self_info.alias.clone();
    let short_fp: String = st.self_info.fingerprint.chars().take(12).collect();
    let ips = st.local_ips.join(", ");
    let port = st.self_info.port;
    let dest = st.destination_dir.display().to_string();
    let auto_accept = st.auto_accept;
    let pin_set = st.receive_pin.is_some();
    drop(st);

    rsx! {
        div { class: "card",
            h3 { class: "card-title",
                if is_ar { "وضع الاستلام النشط" } else { "Active Receiver Status" }
            }
            div { class: "list-item",
                span { if is_ar { "اسم الجهاز" } else { "Device Alias" } }
                strong { "{alias}" }
            }
            div { class: "list-item",
                span { "TLS Fingerprint" }
                span { class: "badge", "{short_fp}…" }
            }
            div { class: "list-item",
                span { "IP / Port" }
                span { class: "muted", "{ips} : {port}" }
            }
            div { class: "list-item",
                span { if is_ar { "مجلد الحفظ" } else { "Save Folder" } }
                span { class: "muted", "{dest}" }
            }
            div { class: "list-item",
                span { if is_ar { "حماية الاستلام برمز PIN" } else { "Receive PIN Protection" } }
                span { class: "badge", if pin_set { "PIN Active" } else { "None" } }
            }
            div { class: "list-item",
                span { if is_ar { "قبول تلقائي بدون سؤال" } else { "Auto-Accept Transfers" } }
                button {
                    class: if auto_accept { "btn btn-primary" } else { "btn" },
                    onclick: move |_| {
                        let next = !app_state.read().auto_accept;
                        let srv = app_state.read().server_handle.clone();
                        app_state.write().auto_accept = next;
                        if let Some(s) = srv {
                            spawn(async move {
                                s.update_auto_accept(next).await;
                            });
                        }
                    },
                    if auto_accept { "ON" } else { "OFF" }
                }
            }
            div { class: "btn-row", style: "margin-top: 10px;",
                button {
                    class: "btn btn-danger",
                    onclick: move |_| {
                        let srv = app_state.read().server_handle.clone();
                        if let Some(s) = srv {
                            spawn(async move {
                                s.cancel_active_session().await;
                                set_transfer_service_active(false);
                            });
                        }
                    },
                    if is_ar {
                        "إلغاء جلسة الاستلام الجارية"
                    } else {
                        "Cancel Active Incoming Session"
                    }
                }
            }
        }
    }
}

#[component]
fn WebShareView(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    let is_ar = st.lang == UiLang::Ar;
    let active = st.web_share_active;
    let scheme = st.self_info.protocol.as_scheme();
    let port = st.self_info.port;
    let ips = st.local_ips.clone();
    let queued_count = st.queue.len();
    let toggle_label = if active {
        if is_ar { "إيقاف مشاركة المتصفح" } else { "Stop Web Share" }
    } else if is_ar {
        "تفعيل مشاركة المتصفح للقائمة الحالية"
    } else {
        "Start Web Share for Queued Files"
    };
    drop(st);

    rsx! {
        div { class: "card",
            h3 { class: "card-title",
                if is_ar {
                    "مشاركة عبر المتصفح (محمية بـ PIN عند تفعيله)"
                } else {
                    "Share via Web Browser (Protected by Receive PIN)"
                }
            }
            p { class: "muted", style: "margin-bottom: 12px;",
                if is_ar {
                    "الملفات في قائمة الإرسال حالياً: {queued_count}"
                } else {
                    "Files currently in Send Queue: {queued_count}"
                }
            }
            button {
                class: if active { "btn btn-danger" } else { "btn btn-primary" },
                onclick: move |_| {
                    let (files, srv) = {
                        let mut s = app_state.write();
                        s.web_share_active = !s.web_share_active;
                        let list = if s.web_share_active { s.queue.clone() } else { Vec::new() };
                        (list, s.server_handle.clone())
                    };
                    if let Some(server) = srv {
                        spawn(async move {
                            server.set_web_share_files(files).await;
                        });
                    }
                },
                "{toggle_label}"
            }

            if active {
                div { style: "margin-top: 14px;",
                    for ip in ips {
                        div { class: "list-item",
                            span { "{scheme}://{ip}:{port}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn SettingsView(mut app_state: Signal<AppState>) -> Element {
    let initial_alias = app_state.read().self_info.alias.clone();
    let initial_pin = app_state.read().receive_pin.clone().unwrap_or_default();
    let mut alias_draft = use_signal(move || initial_alias);
    let mut pin_draft = use_signal(move || initial_pin);

    let st = app_state.read();
    let is_ar = st.lang == UiLang::Ar;
    let checksum_on = st.is_checksum_enabled();
    let https_on = st.is_https();
    let nodelay = st.tuning.tcp_nodelay;
    let parallel = st.tuning.parallel_files;
    drop(st);

    rsx! {
        div { class: "card",
            h3 { class: "card-title",
                if is_ar { "الهوية والأمان والأداء" } else { "Identity, Security & Transport" }
            }

            div { class: "list-item",
                span { if is_ar { "اسم الجهاز (محفوظ)" } else { "Device Alias (Saved)" } }
                div { class: "btn-row",
                    input {
                        class: "btn",
                        value: "{alias_draft}",
                        oninput: move |ev| alias_draft.set(ev.value()),
                    }
                    button {
                        class: "btn btn-primary",
                        onclick: move |_| {
                            let next_alias = alias_draft.read().trim().to_string();
                            if !next_alias.is_empty() {
                                let (cfg_dir, srv) = {
                                    let mut s = app_state.write();
                                    s.self_info.alias = next_alias.clone();
                                    (s.config_dir.clone(), s.server_handle.clone())
                                };
                                save_persisted_alias(&cfg_dir, &next_alias);
                                if let Some(server) = srv {
                                    spawn(async move {
                                        server.update_alias(next_alias).await;
                                    });
                                }
                            }
                        },
                        if is_ar { "حفظ" } else { "Save" }
                    }
                }
            }

            div { class: "list-item",
                span { if is_ar { "رمز PIN للاستلام ومشاركة المتصفح" } else { "Receive & Web Share PIN" } }
                div { class: "btn-row",
                    input {
                        class: "btn",
                        r#type: "password",
                        placeholder: if is_ar { "بدون رمز" } else { "No PIN" },
                        value: "{pin_draft}",
                        oninput: move |ev| pin_draft.set(ev.value()),
                    }
                    button {
                        class: "btn btn-primary",
                        onclick: move |_| {
                            let val = pin_draft.read().trim().to_string();
                            let opt = if val.is_empty() { None } else { Some(val) };
                            let srv = {
                                let mut s = app_state.write();
                                s.receive_pin = opt.clone();
                                s.server_handle.clone()
                            };
                            if let Some(server) = srv {
                                spawn(async move {
                                    server.update_pin(opt).await;
                                });
                            }
                        },
                        if is_ar { "تطبيق" } else { "Apply" }
                    }
                }
            }

            div { class: "list-item",
                div {
                    strong {
                        if is_ar {
                            "حساب SHA-256 مسبقاً قبل الإرسال"
                        } else {
                            "Pre-Upload SHA-256 Checksum"
                        }
                    }
                    div { class: "muted",
                        if is_ar {
                            "اختياري ومغلق افتراضياً مثل LocalSend 1.19"
                        } else {
                            "Opt-in (off by default, matching upstream 1.19)"
                        }
                    }
                }
                button {
                    class: if checksum_on { "btn btn-primary" } else { "btn" },
                    onclick: move |_| {
                        let mut s = app_state.write();
                        s.tuning.checksum_mode = match s.tuning.checksum_mode {
                            ChecksumMode::Disabled => ChecksumMode::VerifyIntegrity,
                            ChecksumMode::VerifyIntegrity => ChecksumMode::Disabled,
                        };
                    },
                    if checksum_on { "ON" } else { "OFF" }
                }
            }

            div { class: "list-item",
                span { if is_ar { "التوازي في رفع الملفات" } else { "Parallel Upload Streams" } }
                button {
                    class: "btn",
                    onclick: move |_| {
                        let mut s = app_state.write();
                        s.tuning.parallel_files = match s.tuning.parallel_files {
                            1 => 2,
                            2 => 4,
                            4 => 6,
                            _ => 1,
                        };
                    },
                    "{parallel}x"
                }
            }

            div { class: "list-item",
                span { "Transport Security" }
                span { class: "badge", if https_on { "HTTPS" } else { "HTTP" } }
            }

            div { class: "list-item",
                span { "Socket TCP_NODELAY" }
                span { class: "badge", if nodelay { "Enabled" } else { "Disabled" } }
            }
        }
    }
}

#[component]
fn ProgressPanel(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    if st.progress.is_empty() {
        return rsx! {};
    }
    let is_ar = st.lang == UiLang::Ar;
    let items: Vec<TransferItemProgress> = st.progress.values().cloned().collect();
    let cancel_handle = st.active_cancel.clone();
    let server_handle = st.server_handle.clone();
    drop(st);

    rsx! {
        div { class: "card",
            div { class: "list-item",
                strong { if is_ar { "حالة النقل المباشر" } else { "Live Transfers" } }
                div { class: "btn-row",
                    button {
                        class: "btn btn-danger",
                        onclick: move |_| {
                            if let Some(cancel) = &cancel_handle {
                                cancel.store(true, Ordering::Release);
                            }
                            if let Some(srv) = server_handle.clone() {
                                spawn(async move {
                                    srv.cancel_active_session().await;
                                    set_transfer_service_active(false);
                                });
                            }
                        },
                        if is_ar { "إلغاء" } else { "Cancel" }
                    }
                    button {
                        class: "btn",
                        onclick: move |_| app_state.write().progress.clear(),
                        if is_ar { "مسح السجل" } else { "Clear" }
                    }
                }
            }
            for item in items {
                ProgressItemRow { item }
            }
        }
    }
}

#[component]
fn QueuedFileRow(mut app_state: Signal<AppState>, item: QueuedFile) -> Element {
    let item_id = item.id.clone();
    let name = item.source.display_name().to_string();
    let size_label = format_mb(item.source.size());
    rsx! {
        div { class: "list-item",
            span { "{name}" }
            div { class: "btn-row",
                span { class: "muted", "{size_label}" }
                button {
                    class: "btn btn-danger",
                    onclick: move |_| {
                        app_state.write().queue.retain(|q| q.id != item_id);
                    },
                    "×"
                }
            }
        }
    }
}

#[component]
fn PeerDeviceRow(mut app_state: Signal<AppState>, peer: PeerDevice, is_ar: bool) -> Element {
    let model_str = peer.device_model.clone().unwrap_or_else(|| "LAN Peer".to_string());
    let peer_ip = peer.ip;
    let peer_port = peer.port;
    let peer_alias = peer.alias.clone();
    rsx! {
        div { class: "list-item",
            div {
                strong { "{peer_alias}" }
                div { class: "muted", "{model_str} · {peer_ip}:{peer_port}" }
            }
            button {
                class: "btn btn-primary",
                onclick: move |_| {
                    let target_peer = peer.clone();
                    spawn(async move {
                        dispatch_send_to_peer(app_state, target_peer, None).await;
                    });
                },
                if is_ar { "إرسال الآن" } else { "Send Now" }
            }
        }
    }
}

#[component]
fn ProgressItemRow(item: TransferItemProgress) -> Element {
    let pct = if item.total_bytes > 0 {
        ((item.transferred_bytes as f64 / item.total_bytes as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        100.0
    };
    rsx! {
        div { style: "margin-top: 10px;",
            div { style: "display:flex;justify-content:space-between;font-size:13px;",
                span { "{item.file_name}" }
                span { class: "muted", "{pct:.1}%" }
            }
            div { class: "progress-track",
                div { class: "progress-fill", style: "width: {pct:.1}%;" }
            }
        }
    }
}

fn format_mb(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    } else {
        format!("{:.2} MB", bytes as f64 / 1_000_000.0)
    }
}
