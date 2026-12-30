//! Notifications on Windows (toasts) and Linux (the desktop's notification service), with Accept
//! and Decline under a request, and Reply under the news of something received. A click on the
//! notification itself brings GlideSend forward with the chat it is about. They are answered
//! while GlideSend runs, as it does while Receive is on.

#[cfg(target_os = "linux")]
pub use linux::post;
#[cfg(windows)]
pub use windows_toast::post;

/// The app icon as a file the notification service can show, written once per start.
#[cfg(any(windows, target_os = "linux"))]
pub fn icon_file() -> Option<std::path::PathBuf> {
    static ICON: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let dir = super::resolve_private_config_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("notification-icon.png");
        std::fs::write(&path, include_bytes!("../../icons/128x128.png")).ok().map(|_| path)
    })
    .clone()
}

/// What a click on the notification did: a request answered, the text typed under Reply sent
/// back, its chat brought forward, or (Reply without a text) that chat with its message field
/// ready.
#[cfg(any(windows, target_os = "linux"))]
fn acted(action: Option<&str>, typed: Option<String>, request: Option<u64>, peer: &str) {
    match (action, request) {
        (Some("accept"), Some(request)) => super::answer_from_notice(request, true),
        (Some("decline"), Some(request)) => super::answer_from_notice(request, false),
        (Some("reply"), _) => match typed.filter(|text| !text.trim().is_empty()) {
            Some(text) => {
                tracing::info!("notification: a reply typed there");
                super::reply_from_notice(peer.to_string(), text);
            }
            None => {
                tracing::info!("notification: Reply tapped, opening the chat to write");
                super::request_reply(peer.to_string());
                super::SHOW_WINDOW.notify_one();
            }
        },
        _ => {
            tracing::info!("notification tapped: opening a chat");
            super::request_chat(peer.to_string());
            super::SHOW_WINDOW.notify_one();
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::super::NoteButtons;
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::Value;

    /// What a desktop lists when its notifications have a text field (KDE Plasma,
    /// SwayNotificationCenter), and the name of the action that shows it. The typed text comes
    /// back in a `NotificationReplied` signal. It is KDE's addition to the freedesktop
    /// specification; GNOME, among others, does not have it.
    const INLINE_REPLY: &str = "inline-reply";

    pub fn post(title: &str, body: &str, peer: &str, popup: bool, buttons: Option<NoteButtons<'_>>) -> bool {
        let shown = Connection::session()
            .and_then(|connection| post_on(&connection, title, body, peer, popup, buttons.as_ref()));
        if let Err(err) = &shown {
            tracing::warn!("notification not shown: {err}");
        }
        shown.is_ok()
    }

    /// The buttons as the notification service takes them: each one's name, then its label.
    /// "default" is a click on the notification itself.
    fn actions<'a>(title: &'a str, buttons: Option<&NoteButtons<'a>>, text_field: bool) -> Vec<&'a str> {
        let mut actions = vec!["default", title];
        match buttons {
            Some(NoteButtons::Answer(b)) => actions.extend(["accept", b.accept, "decline", b.decline]),
            Some(NoteButtons::Reply(r)) if text_field => actions.extend([INLINE_REPLY, r.label]),
            Some(NoteButtons::Reply(r)) => actions.extend(["reply", r.label]),
            None => {}
        }
        actions
    }

    /// `text` as plain words in a body read as markup: the specification has only these three
    /// escaped.
    fn markup(text: &str) -> String {
        text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    }

    fn post_on(
        connection: &Connection,
        title: &str,
        body: &str,
        peer: &str,
        popup: bool,
        buttons: Option<&NoteButtons<'_>>,
    ) -> zbus::Result<()> {
        let service = Proxy::new(
            connection,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )?;
        let reply = match buttons {
            Some(NoteButtons::Reply(r)) => Some(r),
            _ => None,
        };
        let can = service.call::<_, _, Vec<String>>("GetCapabilities", &()).unwrap_or_default();
        let text_field = reply.is_some() && can.iter().any(|c| c == INLINE_REPLY);
        // Where the body is read as markup (GNOME, KDE and most others), "a < b" or a link with an
        // "&" would lose words or not show at all.
        let escaped = can.iter().any(|c| c == "body-markup").then(|| markup(body));
        let body = escaped.as_deref().unwrap_or(body);

        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        if popup {
            hints.insert("urgency", Value::U8(1));
            hints.insert("sound-name", "message-new-instant".into());
        } else {
            hints.insert("urgency", Value::U8(0));
            hints.insert("suppress-sound", true.into());
        }
        if let Some(r) = reply.filter(|_| text_field) {
            hints.insert("x-kde-reply-placeholder-text", r.hint.into());
        }

        // Listened to from before it is shown, so that no answer is missed.
        let signals = service.receive_all_signals()?;
        let icon = super::icon_file().map(|icon| icon.to_string_lossy().into_owned()).unwrap_or_default();
        let id: u32 = service.call(
            "Notify",
            &("GlideSend", 0u32, icon, title, body, actions(title, buttons, text_field), hints, -1i32),
        )?;

        let request = buttons.and_then(NoteButtons::answer).map(|b| b.request);
        let peer = peer.to_string();
        let _ = std::thread::Builder::new().name("notification".into()).spawn(move || {
            for signal in signals {
                let header = signal.header();
                let Some(member) = header.member() else { continue };
                let body = signal.body();
                match member.as_str() {
                    // Closed or timed out: nothing was asked.
                    "NotificationClosed" => match body.deserialize::<(u32, u32)>() {
                        Ok((closed, _)) if closed == id => break,
                        _ => {}
                    },
                    "NotificationReplied" => match body.deserialize::<(u32, String)>() {
                        Ok((replied, text)) if replied == id => {
                            super::acted(Some("reply"), Some(text), request, &peer);
                            break;
                        }
                        _ => {}
                    },
                    "ActionInvoked" => match body.deserialize::<(u32, String)>() {
                        Ok((invoked, action)) if invoked == id => {
                            super::acted(Some(&action), None, request, &peer);
                            break;
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
        });
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::super::super::{AnswerButtons, NoteButtons, ReplyButton};
        use super::{actions, post_on};
        use std::io::BufRead;
        use std::sync::{Arc, Mutex};
        use std::time::Duration;
        use zbus::blocking::connection::Builder;
        use zbus::zvariant::OwnedValue;

        type Shown = Arc<Mutex<Vec<(Vec<String>, Option<String>, String)>>>;

        /// A desktop's notification service whose person types a reply at once, or taps the
        /// button where it has no text field.
        struct Desktop {
            text_field: bool,
            shown: Shown,
        }

        #[zbus::interface(name = "org.freedesktop.Notifications")]
        impl Desktop {
            fn get_capabilities(&self) -> Vec<&'static str> {
                if self.text_field {
                    vec!["body", "body-markup", "actions", "inline-reply"]
                } else {
                    vec!["body", "actions"]
                }
            }

            #[allow(clippy::too_many_arguments)]
            async fn notify(
                &self,
                #[zbus(connection)] connection: &zbus::Connection,
                #[zbus(header)] header: zbus::message::Header<'_>,
                _app: String,
                _replaces: u32,
                _icon: String,
                _title: String,
                body: String,
                actions: Vec<String>,
                hints: std::collections::HashMap<String, OwnedValue>,
                _timeout: i32,
            ) -> u32 {
                let hint = hints
                    .get("x-kde-reply-placeholder-text")
                    .and_then(|v| v.downcast_ref::<&str>().ok())
                    .map(str::to_string);
                self.shown.lock().unwrap().push((actions, hint, body));
                // To the app that asked only, as Plasma does.
                let app = header.sender().unwrap().to_owned();
                let (connection, text_field) = (connection.clone(), self.text_field);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(200));
                    let emit = |member: &str, id: u32, text: &str| {
                        zbus::block_on(connection.emit_signal(
                            Some(app.clone()),
                            "/org/freedesktop/Notifications",
                            "org.freedesktop.Notifications",
                            member,
                            &(id, text),
                        ))
                        .unwrap()
                    };
                    if text_field {
                        // Another notification's reply is not this one's.
                        emit("NotificationReplied", 8, "not ours");
                        emit("NotificationReplied", 7, " أهلا & <hi> ");
                    } else {
                        emit("ActionInvoked", 7, "reply");
                    }
                });
                7
            }
        }

        /// A message bus of the test's own, gone with it.
        struct Bus(std::process::Child, String);

        impl Bus {
            fn start() -> Self {
                let mut daemon = std::process::Command::new("dbus-daemon")
                    .args(["--session", "--nofork", "--print-address"])
                    .stdout(std::process::Stdio::piped())
                    .spawn()
                    .expect("dbus-daemon");
                let mut address = String::new();
                std::io::BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
                Bus(daemon, address.trim().to_string())
            }
        }

        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        fn reply_shown_on(text_field: bool) -> (Vec<String>, Option<String>, String) {
            let bus = Bus::start();
            let shown = Shown::default();
            let _desktop = Builder::address(bus.1.as_str())
                .unwrap()
                .name("org.freedesktop.Notifications")
                .unwrap()
                .serve_at("/org/freedesktop/Notifications", Desktop { text_field, shown: shown.clone() })
                .unwrap()
                .build()
                .unwrap();
            let app = Builder::address(bus.1.as_str()).unwrap().build().unwrap();
            let buttons = NoteButtons::Reply(ReplyButton { label: "Reply", hint: "Type a message" });
            // The peer names the test, since the replies wait in one list for the whole app.
            post_on(&app, "Phone", "a < b & <i>c</i>", "linux-reply-test", true, Some(&buttons)).unwrap();
            std::thread::sleep(Duration::from_millis(900));
            let one = shown.lock().unwrap().pop().unwrap();
            one
        }

        #[test]
        #[ignore = "needs dbus-daemon; CI runs it"]
        fn a_reply_is_typed_in_the_notification_where_the_desktop_can() {
            let (actions, hint, body) = reply_shown_on(true);
            assert_eq!(body, "a &lt; b &amp; &lt;i&gt;c&lt;/i&gt;");
            assert_eq!(actions, ["default", "Phone", "inline-reply", "Reply"]);
            assert_eq!(hint.as_deref(), Some("Type a message"));
            let ours: Vec<_> = super::super::super::NOTICE_REPLIES
                .lock()
                .unwrap()
                .extract_if(.., |(peer, _)| peer == "linux-reply-test")
                .collect();
            assert_eq!(ours, [("linux-reply-test".to_string(), "أهلا & <hi>".to_string())]);

            // GNOME and others: the button opens the chat to write.
            let (actions, hint, body) = reply_shown_on(false);
            assert_eq!(body, "a < b & <i>c</i>");
            assert_eq!(actions, ["default", "Phone", "reply", "Reply"]);
            assert_eq!(hint, None);
            assert_eq!(super::super::super::chat_requests().borrow().as_deref(), Some("linux-reply-test"));
            assert!(super::super::super::take_compose_request());
        }

        #[test]
        fn a_request_keeps_its_answers() {
            let answer =
                NoteButtons::Answer(AnswerButtons { request: 1, accept: "Accept", decline: "Decline" });
            assert_eq!(
                actions("Phone", Some(&answer), false),
                ["default", "Phone", "accept", "Accept", "decline", "Decline"]
            );
            assert_eq!(actions("Phone", None, false), ["default", "Phone"]);
        }
    }
}

/// A toast as Windows takes it. Reply is a text field with its button beside it; Enter in the
/// field presses the button.
#[cfg(any(windows, test))]
fn toast_xml(
    title: &str,
    body: &str,
    icon: Option<&str>,
    popup: bool,
    buttons: Option<&super::NoteButtons<'_>>,
) -> String {
    use super::NoteButtons;
    let icon = icon
        .map(|path| {
            format!(r#"<image placement="appLogoOverride" src="file:///{}" alt="GlideSend"/>"#, xml(path))
        })
        .unwrap_or_default();
    // Without a pop-up wanted, it comes without a sound.
    let audio = if popup { "" } else { r#"<audio silent="true"/>"# };
    let button = |label: &str, action: &str, beside: &str| {
        format!(r#"<action content="{}" arguments="{action}"{beside}/>"#, xml(label))
    };
    let actions = match buttons {
        Some(NoteButtons::Answer(b)) => button(b.accept, "accept", "") + &button(b.decline, "decline", ""),
        Some(NoteButtons::Reply(r)) => {
            format!(r#"<input id="reply" type="text" placeHolderContent="{}"/>"#, xml(r.hint))
                + &button(r.label, "reply", r#" hint-inputId="reply""#)
        }
        None => String::new(),
    };
    format!(
        r#"<toast><visual><binding template="ToastGeneric">{icon}<text>{}</text><text>{}</text></binding></visual>{audio}<actions>{actions}</actions></toast>"#,
        xml(title),
        xml(body)
    )
}

/// `text` inside XML. Characters XML cannot hold are left out: one of them in a received text
/// would keep the whole notification from showing.
#[cfg(any(windows, test))]
fn xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => out.push(c),
        }
    }
    out
}

#[cfg(windows)]
mod windows_toast {
    use super::super::NoteButtons;
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use windows::core::{IInspectable, Interface, Ref, HSTRING};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::{IPropertyValue, TypedEventHandler};
    use windows::UI::Notifications::{ToastActivatedEventArgs, ToastNotification, ToastNotificationManager};

    pub fn post(title: &str, body: &str, peer: &str, popup: bool, buttons: Option<NoteButtons<'_>>) -> bool {
        let icon = super::icon_file().map(|icon| icon.display().to_string());
        let xml = super::toast_xml(title, body, icon.as_deref(), popup, buttons.as_ref());
        let request = buttons.as_ref().and_then(NoteButtons::answer).map(|b| b.request);
        let shown = show(&xml, request, peer.to_string());
        if let Err(err) = &shown {
            tracing::warn!("notification not shown: {err}");
        }
        shown.is_ok()
    }

    fn show(xml: &str, request: Option<u64>, peer: String) -> windows::core::Result<()> {
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        toast.Activated(&TypedEventHandler::new(move |_, event: Ref<'_, IInspectable>| {
            let event = event.as_ref().and_then(|e| e.cast::<ToastActivatedEventArgs>().ok());
            // A click on the notification itself comes without arguments.
            let action = event
                .as_ref()
                .and_then(|e| e.Arguments().ok())
                .map(|a| a.to_string_lossy())
                .filter(|a| !a.is_empty());
            super::acted(action.as_deref(), event.as_ref().and_then(typed), request, &peer);
            Ok(())
        }))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id()))?.Show(&toast)
    }

    /// What was typed in the text field. None before Windows 10 1903, which does not pass it on
    /// here: Reply then opens the chat.
    fn typed(event: &ToastActivatedEventArgs) -> Option<String> {
        let value = event.UserInput().ok()?.Lookup(&HSTRING::from("reply")).ok()?;
        text_of(&value)
    }

    fn text_of(value: &IInspectable) -> Option<String> {
        Some(value.cast::<IPropertyValue>().ok()?.GetString().ok()?.to_string_lossy())
    }

    /// The name toasts come under. An app not installed from the Store has its own name there only
    /// once it is registered for this user (HKCU\Software\Classes\AppUserModelId); if that
    /// fails, toasts come under PowerShell's name rather than not at all.
    fn app_id() -> &'static str {
        static ID: OnceLock<&'static str> = OnceLock::new();
        ID.get_or_init(|| {
            if register_app_id() {
                "dev.glidesend.app"
            } else {
                r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe"
            }
        })
    }

    fn register_app_id() -> bool {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const KEY: &str = r"HKCU\Software\Classes\AppUserModelId\dev.glidesend.app";
        let reg = std::env::var_os("SystemRoot")
            .map(|root| PathBuf::from(root).join("System32").join("reg.exe"))
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\reg.exe"));
        let mut values = vec![("DisplayName", "GlideSend".to_string())];
        if let Some(icon) = super::icon_file() {
            values.push(("IconUri", icon.display().to_string()));
        }
        values.iter().all(|(name, value)| {
            std::process::Command::new(&reg)
                .args(["add", KEY, "/v", name, "/t", "REG_SZ", "/d", value, "/f"])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        })
    }

    #[cfg(test)]
    mod tests {
        use super::super::super::{NoteButtons, ReplyButton};
        use windows::core::HSTRING;
        use windows::Data::Xml::Dom::XmlDocument;
        use windows::Foundation::PropertyValue;
        use windows::UI::Notifications::ToastNotification;

        /// Windows itself reads the toast, with a text that has all XML minds about.
        #[test]
        fn windows_takes_the_toast_and_its_text_field() {
            let buttons = NoteButtons::Reply(ReplyButton { label: "D'acord", hint: "\"a\" & <b>" });
            let icon = Some(r"C:\Users\O'Neil & co\icon.png");
            let xml = super::super::toast_xml("Phone", "1 < 2 & 'x'\u{1b}\nأهلا", icon, false, Some(&buttons));
            let document = XmlDocument::new().unwrap();
            document.LoadXml(&HSTRING::from(&xml)).unwrap();
            ToastNotification::CreateToastNotification(&document).unwrap();
            let input = document.SelectSingleNode(&HSTRING::from("//actions/input[@id='reply']")).unwrap();
            assert!(input.GetXml().unwrap().to_string_lossy().contains("placeHolderContent"));
            document.SelectSingleNode(&HSTRING::from("//action[@hint-inputId='reply']")).unwrap();
        }

        #[test]
        fn a_typed_text_is_read_back() {
            let value = PropertyValue::CreateString(&HSTRING::from("أهلا")).unwrap();
            assert_eq!(super::text_of(&value).as_deref(), Some("أهلا"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{AnswerButtons, NoteButtons, ReplyButton};
    use super::toast_xml;

    #[test]
    fn a_toast_replies_in_a_text_field_and_answers_with_buttons() {
        let reply = NoteButtons::Reply(ReplyButton { label: "Reply", hint: "Type a message" });
        let toast = toast_xml("Phone", "hi", None, true, Some(&reply));
        assert!(toast.contains(
            r#"<actions><input id="reply" type="text" placeHolderContent="Type a message"/><action content="Reply" arguments="reply" hint-inputId="reply"/></actions>"#
        ));

        let answer = NoteButtons::Answer(AnswerButtons { request: 1, accept: "D'acord", decline: "No" });
        let toast = toast_xml("<Phone>", "a\u{1b}&b", None, false, Some(&answer));
        assert!(toast.contains(r#"<action content="D&apos;acord" arguments="accept"/>"#));
        assert!(toast.contains("<text>&lt;Phone&gt;</text><text>a&amp;b</text>"));
        assert!(toast.contains(r#"<audio silent="true"/>"#));
        assert!(!toast.contains("<input"));
    }
}
