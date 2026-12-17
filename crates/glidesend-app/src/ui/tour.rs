//! The walkthrough of the main screen on the first start.

use super::*;

/// One stop of the walkthrough: the element marked `data-tour="<target>"` and what it does.
pub(super) struct TourStop {
    pub(super) target: &'static str,
    pub(super) title: &'static str,
    pub(super) text: &'static str,
}

/// The walkthrough's stops, in the order of the main screen. A stop whose element this device
/// does not show (the Apps tile on a computer, a device row while there is none) is left out.
pub(super) const TOUR: [TourStop; 19] = [
    TourStop { target: "me", title: "tour.this_is_you", text: "tour.the_name_others_see_tap_it" },
    TourStop { target: "receive", title: "device_list.receive", text: "tour.turn_it_on_when_you_want" },
    TourStop { target: "info", title: "tour.this_device", text: "tour.its_name_address_and_port_for" },
    TourStop { target: "quick-save", title: "common.quick_save", text: "tour.off_asks_before_each_transfer" },
    TourStop { target: "send-files", title: "device_list.file", text: "tour.pick_files_to_send" },
    TourStop {
        target: "send-media",
        title: "device_list.media",
        text: "tour.pick_from_your_photos_and_videos",
    },
    TourStop { target: "send-paste", title: "common.paste", text: "tour.send_what_you_copied" },
    TourStop { target: "send-text", title: "common.text", text: "tour.type_a_message_or_paste_a" },
    TourStop { target: "send-folder", title: "common.folder", text: "tour.a_whole_folder_with_the_folders" },
    TourStop { target: "send-apps", title: "device_list.app", text: "tour.send_an_app_installed_on_this" },
    TourStop {
        target: "share-app",
        title: "common.send_glidesend",
        text: "tour.give_glidesend_to_a_phone_nearby",
    },
    TourStop { target: "scan", title: "device_list.scan", text: "tour.look_for_devices_on_the_network" },
    TourStop {
        target: "address",
        title: "device_list.manual_sending",
        text: "tour.reach_a_device_by_its_address",
    },
    TourStop { target: "fast-mode", title: "common.fast_mode", text: "tour.a_direct_wi_fi_link_between" },
    TourStop { target: "scan-code", title: "common.scan_code", text: "tour.join_the_fast_mode_of_another" },
    TourStop { target: "favorites", title: "common.favorites", text: "tour.the_devices_you_marked_with_a" },
    TourStop { target: "send-menu", title: "device_list.send_mode", text: "tour.one_device_at_a_time_or" },
    TourStop {
        target: "filters",
        title: "tour.all_online_favorites",
        text: "tour.show_every_device_the_ones_online",
    },
    TourStop { target: "device-row", title: "tour.a_device", text: "tour.tap_it_to_open_its_chat" },
];

/// The settings tab, the walkthrough's last stop.
pub(super) const TOUR_LAST: TourStop = TourStop {
    target: "settings",
    title: "tour.settings",
    text: "tour.your_name_colors_language_where_files",
};

/// Where an element of the walkthrough is in the window, and the window's size, in CSS pixels.
#[derive(Clone, Copy, PartialEq, Debug, serde::Deserialize)]
pub(super) struct TourSpot {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) w: f64,
    pub(super) h: f64,
    pub(super) vw: f64,
    pub(super) vh: f64,
}

/// The stops this device shows (indexes into [`TOUR`], then [`TOUR_LAST`] as `TOUR.len()`).
pub(super) async fn tour_stops_here() -> Vec<usize> {
    let targets: Vec<&str> = TOUR.iter().chain([&TOUR_LAST]).map(|s| s.target).collect();
    let script = format!(
        "const shown = (t) => Array.from(document.querySelectorAll(`[data-tour=\"${{t}}\"]`))
            .some((e) => {{ const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; }});
        return {}.map((t, i) => shown(t) ? i : -1).filter((i) => i >= 0);",
        serde_json::to_string(&targets).unwrap_or_default()
    );
    document::eval(&script).join::<Vec<usize>>().await.unwrap_or_default()
}

/// Brings the element of `target` into view and measures it.
pub(super) async fn tour_measure(target: &str) -> Option<TourSpot> {
    let script = format!(
        "const e = Array.from(document.querySelectorAll('[data-tour=\"{target}\"]'))
            .find((e) => {{ const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; }});
        if (!e) return null;
        e.scrollIntoView({{ block: 'nearest', inline: 'nearest' }});
        const r = e.getBoundingClientRect();
        return {{ x: r.left, y: r.top, w: r.width, h: r.height, vw: window.innerWidth, vh: window.innerHeight }};"
    );
    document::eval(&script).join::<Option<TourSpot>>().await.ok().flatten()
}

/// Ends the walkthrough; the first start does not show it again.
pub(super) fn end_tour(mut app_state: Signal<AppState>) {
    let mut st = app_state.write();
    st.tour = None;
    save_pref(&st.config_dir, "tour_seen", "1");
    tracing::info!("walkthrough closed");
}

/// The walkthrough: the screen dimmed around one element of the main screen at a time, a card
/// saying what it does, and the spot gliding to the next one (CSS transitions; nothing moves
/// between stops). It waits while a window is open over the device list.
#[component]
pub(super) fn Tour(mut app_state: Signal<AppState>) -> Element {
    let step = use_memo(move || app_state.read().tour);
    let waiting = use_memo(move || {
        let st = app_state.read();
        st.whats_new.is_some()
            || st.crash_note.is_some()
            || st.diag_open
            || st.battery_open
            || st.pin_for.is_some()
            || st.tab != ActiveTab::Devices
            // On a phone a chat covers the device list.
            || st.open_chat.is_some()
            // A request to receive comes first.
            || st
                .transfers
                .iter()
                .any(|t| t.direction == TransferDirection::Receiving && t.status == TransferStatus::Asking)
    });
    let mut stops = use_signal(Vec::<usize>::new);
    let mut spot = use_signal(|| None::<(usize, TourSpot)>);
    let mut resized = use_signal(|| 0u32);
    let lang = app_state.peek().lang;
    use_effect(move || {
        let (Some(at), false) = (step(), waiting()) else {
            spot.set(None);
            return;
        };
        let _ = resized();
        spawn(async move {
            // The stops are found once, as the walkthrough starts; a computer has fewer.
            if at == 0 || stops.peek().is_empty() {
                stops.set(tour_stops_here().await);
            }
            let here = stops.peek().clone();
            let Some(&stop) = here.get(at) else {
                if !here.is_empty() {
                    end_tour(app_state);
                }
                return;
            };
            let target = TOUR.get(stop).unwrap_or(&TOUR_LAST).target;
            match tour_measure(target).await {
                Some(found) => spot.set(Some((stop, found))),
                // Gone meanwhile (a device left the list): on to the next.
                None => app_state.write().tour = Some(at + 1),
            }
        });
    });
    let (Some(at), false, Some((stop, s))) = (step(), waiting(), spot()) else {
        return rsx! {};
    };
    let count = stops.read().len();
    let info = TOUR.get(stop).unwrap_or(&TOUR_LAST);
    let last = at + 1 >= count;
    const PAD: f64 = 6.0;
    const GAP: f64 = 14.0;
    let (x, y, w, h) = (s.x - PAD, s.y - PAD, s.w + 2.0 * PAD, s.h + 2.0 * PAD);
    // The card goes under the spot when the lower part of the window has room, else over it;
    // always inside the window.
    let card_w = (s.vw - 32.0).min(340.0);
    let card_x = (x + w / 2.0 - card_w / 2.0).clamp(16.0, (s.vw - card_w - 16.0).max(16.0));
    let under = y + h / 2.0 < s.vh * 0.55;
    let (card_y, lift) = if under { (y + h + GAP, "0%") } else { (y - GAP, "-100%") };
    let next = move |_| {
        if last {
            end_tour(app_state);
        } else {
            app_state.write().tour = Some(at + 1);
        }
    };
    let back = move |_| app_state.write().tour = Some(at.saturating_sub(1));
    rsx! {
        div {
            class: "tour",
            onresize: move |_| resized += 1,
            div {
                class: "tour-spot",
                style: "left: {x}px; top: {y}px; width: {w}px; height: {h}px;",
            }
            div {
                class: "tour-card",
                role: "dialog",
                style: "left: {card_x}px; top: {card_y}px; width: {card_w}px; transform: translateY({lift});",
                div { class: "tour-count",
                    {lang.format("tour.step_of_count", &[("step", (at + 1).to_string()), ("count", count.to_string())])}
                }
                div { class: "tour-title", {tr(lang, info.title)} }
                div { class: "tour-text", {tr(lang, info.text)} }
                div { class: "tour-actions",
                    button {
                        class: "text-btn",
                        "data-back": "3",
                        "data-tour-skip": "1",
                        onclick: move |_| end_tour(app_state),
                        {tr(lang, "tour.skip")}
                    }
                    span { class: "grow" }
                    if at > 0 {
                        button { class: "text-btn", onclick: back, {tr(lang, "tour.back")} }
                    }
                    button { class: "tour-next", "data-tour-next": "1", onclick: next,
                        if last {
                            {tr(lang, "tour.done")}
                        } else {
                            {tr(lang, "tour.next")}
                        }
                    }
                }
            }
        }
    }
}
