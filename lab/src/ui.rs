//! The window: what to send, who is around, and how every protocol did so far.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use dioxus::desktop::{Config, LogicalSize, WindowBuilder};
use dioxus::prelude::*;
use glidelab::airplay::{Speaker, Takes};
use glidelab::engine::{Device, Engine, Service, Stage, State, Tally, Transfer};
use glidelab::event::{Failure, Offer, Proto};
use glidelab::quickshare::What;
use tokio::runtime::Runtime;

static RUNTIME: OnceLock<Runtime> = OnceLock::new();
static ENGINE: OnceLock<Engine> = OnceLock::new();

fn engine() -> &'static Engine {
    ENGINE.get().expect("set before the window")
}

/// Runs `with` where the engine can start tasks.
fn act(with: impl FnOnce(&Engine)) {
    let _inside = RUNTIME.get().expect("set before the window").enter();
    with(engine());
}

pub fn run() {
    let runtime = RUNTIME.get_or_init(|| Runtime::new().expect("a runtime"));
    let _ = ENGINE.set({
        let _inside = runtime.enter();
        Engine::start(crate::cli::options())
    });
    let window = WindowBuilder::new()
        .with_title("GlideSend Lab")
        .with_inner_size(LogicalSize::new(1080.0, 760.0))
        .with_min_inner_size(LogicalSize::new(760.0, 520.0));
    let data = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("glidesend-lab");
    dioxus::LaunchBuilder::desktop()
        .with_cfg(Config::new().with_window(window).with_menu(None).with_data_directory(data))
        .launch(App);
}

fn size(bytes: u64) -> String {
    match bytes as f64 {
        b if b < 1e3 => format!("{b} B"),
        b if b < 1e6 => format!("{:.0} KB", b / 1e3),
        b if b < 1e9 => format!("{:.1} MB", b / 1e6),
        b => format!("{:.2} GB", b / 1e9),
    }
}

fn speed(bytes: f64) -> String {
    format!("{:.1} MB/s", bytes / 1e6)
}

fn several(files: usize) -> String {
    match files {
        2 => "ملفين".into(),
        3..=10 => format!("{files} ملفات"),
        n => format!("{n} ملف"),
    }
}

fn why(failure: &Failure) -> String {
    match failure {
        Failure::Rejected => "الجهاز التاني رفض".into(),
        Failure::RejectedHere => "اترفض من هنا".into(),
        Failure::NoSpace => "المساحة مش كفاية".into(),
        Failure::NotAnswered => "محدش رد في الوقت".into(),
        Failure::Cancelled => "اتلغى".into(),
        Failure::NotScanned => "محدش صوّر الكود في 3 دقايق".into(),
        Failure::CannotConnect(why) => format!("مقدرش يتصل بالجهاز ({why})"),
        Failure::Other(why) => format!("فشل ({why})"),
    }
}

fn service_text(service: Option<&Service>, proto: Proto) -> (&'static str, String) {
    match (service, proto) {
        (Some(Service::Off(_)), Proto::AirDrop) => ("off", "مش متاح على الجهاز ده، محتاج ماك".into()),
        (Some(Service::Off(why)), _) => ("bad", format!("مشتغلش ({why})")),
        (Some(Service::On(_)), Proto::QuickShare) => ("on", "شغال وظاهر للموبايلات على نفس الواي فاي".into()),
        (Some(Service::On(_)), Proto::LocalSend) => ("on", "شغال وظاهر لجلايد وLocalSend".into()),
        (Some(Service::On(_)), Proto::AirDrop) => {
            ("on", "الإرسال من هنا، والاستقبال الماك بيعمله لوحده".into())
        }
        (Some(Service::On(_)), Proto::AirPlay) => ("on", "بيدور على سماعات وشاشات".into()),
        _ => ("wait", "بيبدأ".into()),
    }
}

/// The record as text, to paste in the chat.
fn report(s: &State) -> String {
    let mut out = format!(
        "GlideSend Lab {} · {} {}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    for proto in Proto::ALL {
        out += &format!("{}: {:?}\n", proto.name(), s.services.get(proto.name()));
        for incoming in [false, true] {
            if let Some(t) = s.tallies.get(&(proto.name(), incoming)) {
                let way = if incoming { "receive" } else { "send" };
                out += &format!("  {way}: {} ok, {} failed", t.ok, t.failed);
                if t.best > 0.0 {
                    out += &format!(", best {}", speed(t.best));
                }
                if let Some(why) = &t.last_failure {
                    out += &format!(", last failure: {why}");
                }
                out.push('\n');
            }
        }
    }
    // Kinds only: the names of a person's devices and files stay out of what they paste.
    for d in &s.devices {
        out += &format!("device: {} {}\n", d.proto.name(), d.model);
    }
    for d in &s.speakers {
        out += &format!("AirPlay device: {} {:?}\n", d.model, d.takes);
    }
    for t in s.transfers.iter().take(30) {
        let stage = match &t.stage {
            Stage::Failed(why) => format!("failed: {why}"),
            stage => format!("{stage:?}"),
        };
        let way = if t.incoming { "receive" } else { "send" };
        out += &format!("- {} {way} {} of {}: {stage}\n", t.proto.name(), size(t.done), size(t.total));
    }
    out
}

fn open(target: &std::ffi::OsStr) {
    let program = match std::env::consts::OS {
        "macos" => "open",
        "windows" => "explorer",
        _ => "xdg-open",
    };
    let _ = std::process::Command::new(program).arg(target).spawn();
}

#[component]
fn App() -> Element {
    let mut state = use_signal(|| engine().state());
    use_future(move || async move {
        let mut changed = engine().watch();
        while changed.changed().await.is_ok() {
            let now = engine().state();
            if *state.peek() != now {
                state.set(now);
            }
            // Ten pictures a second are enough for a moving bar.
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    let mut files = use_signal(Vec::<PathBuf>::new);
    let mut text = use_signal(String::new);
    let mut copied = use_signal(|| false);
    let what = use_memo(move || {
        let words = text.read().trim().to_string();
        match (files.read().is_empty(), words.is_empty()) {
            (false, _) => Some(What::Files(files.read().clone())),
            (true, false) => Some(What::Text(words)),
            _ => None,
        }
    });
    let s = state.read();
    let ready = what.read().is_some();
    let total: u64 = files.read().iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
    let count = files.read().len();
    let picked = match count {
        0 => String::new(),
        1 => files.read()[0].file_name().unwrap_or_default().to_string_lossy().into_owned(),
        n => several(n),
    };

    rsx! {
        style { {include_str!("ui.css")} }
        div { class: "app", dir: "rtl", lang: "ar",
            header {
                h1 { "GlideSend Lab" }
                p {
                    "اسم الجهاز ده عند الباقي: "
                    bdi { "{s.name}" }
                }
            }
            for offer in s.offers.iter().cloned() {
                Asking { key: "{offer.id}", offer }
            }
            div { class: "columns",
                main {
                    section {
                        h2 { "هتبعت إيه؟" }
                        div { class: "pick",
                            button {
                                onclick: move |_| async move {
                                    if let Some(chosen) = rfd::AsyncFileDialog::new().pick_files().await {
                                        files.set(chosen.iter().map(|f| f.path().to_path_buf()).collect());
                                    }
                                },
                                "اختار ملفات"
                            }
                            if count > 0 {
                                span { class: "chosen",
                                    bdi { "{picked}" }
                                    " · "
                                    bdi { {size(total)} }
                                }
                                button { class: "quiet", onclick: move |_| files.write().clear(), "شيلهم" }
                            } else {
                                input {
                                    dir: "auto",
                                    placeholder: "أو اكتب نص أو لينك",
                                    // Not `value`: written back a moment late, it would eat fast typing.
                                    initial_value: "{text}",
                                    oninput: move |e| text.set(e.value()),
                                }
                            }
                        }
                    }
                    section {
                        h2 { "لمين؟" }
                        if let Some((id, url)) = s.code.clone() {
                            Code { id, url }
                        } else {
                            div { class: "row lead",
                                div {
                                    strong { "موبايل سامسونج أو أندرويد" }
                                    small { "كود QR، يتصور بكاميرا الموبايل، وبعدها Quick Share بيفتح" }
                                }
                                button {
                                    class: "go",
                                    disabled: !ready,
                                    onclick: move |_| if let Some(w) = what() { act(|e| e.send_by_code(w)) },
                                    "اعرض الكود"
                                }
                            }
                        }
                        if glidelab::airdrop::HERE {
                            div { class: "row",
                                div {
                                    strong { "AirDrop" }
                                    small { "آيفون أو آيباد أو ماك، ملفات بس. بتختار الجهاز من شباك أبل" }
                                }
                                button {
                                    disabled: count == 0,
                                    onclick: move |_| engine().air_drop(files()),
                                    "ابعت"
                                }
                            }
                        }
                        for device in s.devices.iter().cloned() {
                            Target { key: "{device.key}", device, what: what() }
                        }
                        if s.devices.is_empty() {
                            p { class: "empty",
                                "لسه مفيش أجهزة ظاهرة. افتح جلايد أو LocalSend على جهاز تاني على نفس الواي فاي."
                            }
                        }
                    }
                    section {
                        h2 { "صوت وشاشة (AirPlay)" }
                        for speaker in s.speakers.iter().cloned() {
                            Sound { key: "{speaker.id}", speaker }
                        }
                        if s.speakers.is_empty() {
                            p { class: "empty", "مفيش سماعة أو تلفزيون AirPlay ظاهر على الشبكة." }
                        }
                        if cfg!(target_os = "macos") {
                            div { class: "row",
                                div {
                                    strong { "عرض شاشة الماك" }
                                    small { "بيفتح إعدادات الشاشات في الماك، والعرض نفسه من نظام أبل" }
                                }
                                button {
                                    onclick: move |_| {
                                        open("x-apple.systempreferences:com.apple.Displays-Settings.extension".as_ref())
                                    },
                                    "افتح"
                                }
                            }
                        }
                    }
                }
                aside {
                    section {
                        h2 { "إيه اللي نجح" }
                        for proto in Proto::ALL {
                            Card {
                                key: "{proto.name()}",
                                proto,
                                service: s.services.get(proto.name()).cloned(),
                                sent: s.tallies.get(&(proto.name(), false)).cloned(),
                                came: s.tallies.get(&(proto.name(), true)).cloned(),
                            }
                        }
                        div { class: "pick",
                            button {
                                onclick: move |_| {
                                    let words = report(&engine().state());
                                    copied.set(arboard::Clipboard::new().and_then(|mut c| c.set_text(words)).is_ok());
                                },
                                if copied() { "اتنسخت" } else { "انسخ النتيجة" }
                            }
                            button { class: "quiet", onclick: move |_| open(engine().state().dir.as_os_str()), "افتح فولدر الملفات" }
                        }
                    }
                    if !s.transfers.is_empty() {
                        section {
                            h2 { "العمليات" }
                            for transfer in s.transfers.iter().take(40).cloned() {
                                Line { key: "{transfer.id}", transfer }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Asking(offer: Offer) -> Element {
    let (yes, no) = (offer.id.clone(), offer.id.clone());
    let about = match (&offer.text, &offer.files[..]) {
        (Some(text), _) => text.clone(),
        (None, [one]) => one.0.clone(),
        (None, files) => several(files.len()),
    };
    rsx! {
        div { class: "asking", role: "alertdialog",
            div {
                strong {
                    bdi { "{offer.from}" }
                    " عايز يبعتلك"
                }
                small {
                    bdi { "{about}" }
                    if !offer.files.is_empty() {
                        " · "
                        bdi { {size(offer.total())} }
                    }
                    " · {offer.proto.name()}"
                }
            }
            if let Some(pin) = &offer.pin {
                div { class: "pin",
                    small { "نفس الرقم على الموبايل؟" }
                    b { dir: "ltr", "{pin}" }
                }
            }
            button { class: "go", onclick: move |_| act(|e| e.answer(&yes, true)), "استقبل" }
            button { onclick: move |_| act(|e| e.answer(&no, false)), "ارفض" }
        }
    }
}

#[component]
fn Code(id: String, url: String) -> Element {
    let drawn = use_memo(use_reactive!(|url| {
        let code = qrcodegen::QrCode::encode_text(&url, qrcodegen::QrCodeEcc::Medium).ok()?;
        let mut path = String::new();
        for y in 0..code.size() {
            for x in 0..code.size() {
                if code.get_module(x, y) {
                    path += &format!("M{} {}h1v1h-1z", x + 4, y + 4);
                }
            }
        }
        Some((code.size() + 8, path))
    }));
    rsx! {
        div { class: "code",
            if let Some((side, path)) = drawn() {
                svg { view_box: "0 0 {side} {side}", role: "img", "shape-rendering": "crispEdges",
                    rect { width: "{side}", height: "{side}", fill: "#fff" }
                    path { d: "{path}", fill: "#000" }
                }
            }
            div {
                strong { "صوّر الكود بكاميرا الموبايل" }
                p { "الموبايل لازم يكون على نفس الواي فاي. دوس على اللينك اللي هيظهر، واقبل من Quick Share." }
                button { onclick: move |_| act(|e| e.stop(&id)), "إلغاء" }
            }
        }
    }
}

#[component]
fn Target(device: Device, what: Option<What>) -> Element {
    let kind = match &device.model[..] {
        "phone" => "موبايل",
        "tablet" => "تابلت",
        "computer" => "كمبيوتر",
        other => other,
    };
    let ready = what.is_some();
    let key = device.key.clone();
    rsx! {
        div { class: "row",
            div {
                strong { dir: "auto", "{device.name}" }
                small {
                    "{device.proto.name()}"
                    if !kind.is_empty() {
                        " · "
                        bdi { "{kind}" }
                    }
                }
            }
            button {
                disabled: !ready,
                onclick: move |_| if let Some(w) = what.clone() { act(|e| e.send(&key, w)) },
                "ابعت"
            }
        }
    }
}

#[component]
fn Sound(speaker: Speaker) -> Element {
    let (chime, song) = (speaker.clone(), speaker.clone());
    rsx! {
        div { class: "row",
            div {
                strong { dir: "auto", "{speaker.name}" }
                small {
                    match speaker.takes {
                        Takes::Sound => "بتستقبل صوت من هنا",
                        _ if cfg!(target_os = "macos") => "محتاجة AirPlay 2، جربها من إعدادات الماك",
                        _ => "محتاجة AirPlay 2، مش مدعومة هنا",
                    }
                }
            }
            if speaker.takes == Takes::Sound {
                button { onclick: move |_| act(|e| e.play(chime.clone(), None)), "جرب نغمة" }
                button {
                    onclick: move |_| {
                        let speaker = song.clone();
                        async move {
                            let sounds = ["mp3", "m4a", "aac", "wav", "flac", "ogg"];
                            if let Some(f) = rfd::AsyncFileDialog::new().add_filter("sound", &sounds).pick_file().await {
                                act(|e| e.play(speaker, Some(f.path().to_path_buf())));
                            }
                        }
                    },
                    "شغل ملف"
                }
            }
        }
    }
}

#[component]
fn Card(proto: Proto, service: Option<Service>, sent: Option<Tally>, came: Option<Tally>) -> Element {
    let (class, text) = service_text(service.as_ref(), proto);
    // What the system does alone, or what the protocol has no way for, gets no line here.
    let sends = if proto == Proto::AirPlay { "تشغيل" } else { "إرسال" };
    let receives = matches!(proto, Proto::QuickShare | Proto::LocalSend);
    rsx! {
        div { class: "card {class}",
            strong { "{proto.name()}" }
            small { "{text}" }
            if class != "off" {
                Score { way: sends, tally: sent }
                if receives {
                    Score { way: "استقبال", tally: came }
                }
            }
        }
    }
}

#[component]
fn Score(way: &'static str, tally: Option<Tally>) -> Element {
    let t = tally.unwrap_or_default();
    rsx! {
        div { class: "score",
            span { "{way}" }
            if t.ok + t.failed == 0 {
                span { class: "none", "لسه متجربش" }
            }
            if t.ok > 0 {
                span { class: "good", "نجح {t.ok}" }
            }
            if t.failed > 0 {
                span { class: "fail", "فشل {t.failed}" }
            }
            if t.best > 0.0 {
                bdi { class: "none", {speed(t.best)} }
            }
        }
    }
}

#[component]
fn Line(transfer: Transfer) -> Element {
    let t = transfer;
    let id = t.id.clone();
    let part = if t.total > 0 { (t.done as f64 / t.total as f64 * 100.0).min(100.0) } else { 0.0 };
    let peer = if t.peer == "QR" { "كود QR".to_string() } else { t.peer.clone() };
    let sound = t.proto == Proto::AirPlay;
    rsx! {
        div { class: "line",
            div { class: "top",
                span { if t.incoming { "من " } else { "إلى " } bdi { "{peer}" } }
                small { "{t.proto.name()}" }
            }
            if !t.what.is_empty() {
                small { class: "what", dir: "auto", "{t.what}" }
            }
            match &t.stage {
                Stage::Waiting => rsx! {
                    small {
                        "مستني الموافقة"
                        if let Some(pin) = &t.pin {
                            " · الرقم "
                            b { dir: "ltr", "{pin}" }
                        }
                    }
                },
                Stage::Moving => rsx! {
                    div { class: "bar", div { width: "{part:.1}%" } }
                    if sound {
                        small { "شغال، {t.done} من {t.total} ثانية" }
                    } else {
                        small {
                            bdi { {size(t.done)} }
                            " من "
                            bdi { {size(t.total)} }
                            " · "
                            bdi { {speed(t.speed)} }
                        }
                    }
                },
                Stage::Done => rsx! {
                    small { class: "good",
                        if t.proto == Proto::AirDrop { "نظام أبل قال إنه اتبعت" } else if sound { "الصوت اتبعت للسماعة كله" } else { "تم" }
                        if !sound && t.done > 0 {
                            " · "
                            bdi { {size(t.done)} }
                        }
                        if t.speed > 0.0 {
                            " · "
                            bdi { {speed(t.speed)} }
                        }
                    }
                    if let Some(text) = &t.text {
                        p { class: "text", dir: "auto", "{text}" }
                    }
                },
                Stage::Failed(failure) => rsx! {
                    small { class: "fail", {why(failure)} }
                },
            }
            if matches!(t.stage, Stage::Waiting | Stage::Moving) && t.proto != Proto::AirDrop && !(t.incoming && t.stage == Stage::Waiting) {
                button { class: "quiet", onclick: move |_| act(|e| e.stop(&id)), "وقف" }
            }
        }
    }
}
