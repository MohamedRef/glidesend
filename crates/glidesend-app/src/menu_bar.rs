//! The Mac's menu bar, in the app's language. Its Edit menu is also what makes Cmd+C, Cmd+V and
//! the rest work in the page.

use dioxus::desktop::muda::{Menu, PredefinedMenuItem, Submenu};
use dioxus::prelude::*;

use crate::locale::UiLang;
use crate::state::AppState;

struct MenuBar {
    menu: Menu,
    edit: Submenu,
    window: Submenu,
    hide: PredefinedMenuItem,
    hide_others: PredefinedMenuItem,
    show_all: PredefinedMenuItem,
    quit: PredefinedMenuItem,
    undo: PredefinedMenuItem,
    redo: PredefinedMenuItem,
    cut: PredefinedMenuItem,
    copy: PredefinedMenuItem,
    paste: PredefinedMenuItem,
    select_all: PredefinedMenuItem,
    minimize: PredefinedMenuItem,
    zoom: PredefinedMenuItem,
    full_screen: PredefinedMenuItem,
    close: PredefinedMenuItem,
}

impl MenuBar {
    /// Makes the menus and puts them in the menu bar.
    fn show(lang: UiLang) -> dioxus::desktop::muda::Result<Self> {
        let line = PredefinedMenuItem::separator;
        let bar = Self {
            menu: Menu::new(),
            edit: Submenu::new("", true),
            window: Submenu::new("", true),
            hide: PredefinedMenuItem::hide(None),
            hide_others: PredefinedMenuItem::hide_others(None),
            show_all: PredefinedMenuItem::show_all(None),
            quit: PredefinedMenuItem::quit(None),
            undo: PredefinedMenuItem::undo(None),
            redo: PredefinedMenuItem::redo(None),
            cut: PredefinedMenuItem::cut(None),
            copy: PredefinedMenuItem::copy(None),
            paste: PredefinedMenuItem::paste(None),
            select_all: PredefinedMenuItem::select_all(None),
            minimize: PredefinedMenuItem::minimize(None),
            zoom: PredefinedMenuItem::maximize(None),
            full_screen: PredefinedMenuItem::fullscreen(None),
            close: PredefinedMenuItem::close_window(None),
        };
        // macOS shows the first menu under the app's own name.
        let app = Submenu::new("GlideSend", true);
        app.append_items(&[&bar.hide, &bar.hide_others, &bar.show_all, &line(), &bar.quit])?;
        bar.edit.append_items(&[
            &bar.undo,
            &bar.redo,
            &line(),
            &bar.cut,
            &bar.copy,
            &bar.paste,
            &line(),
            &bar.select_all,
        ])?;
        bar.window.append_items(&[&bar.minimize, &bar.zoom, &bar.full_screen, &line(), &bar.close])?;
        bar.menu.append_items(&[&app, &bar.edit, &bar.window])?;
        bar.set_lang(lang);
        bar.menu.init_for_nsapp();
        bar.window.set_as_windows_menu_for_nsapp();
        Ok(bar)
    }

    fn set_lang(&self, lang: UiLang) {
        self.edit.set_text(lang.t("menu_bar.edit"));
        self.window.set_text(lang.t("menu_bar.window"));
        self.hide.set_text(lang.t("menu_bar.hide_glidesend"));
        self.hide_others.set_text(lang.t("menu_bar.hide_others"));
        self.show_all.set_text(lang.t("menu_bar.show_all"));
        self.quit.set_text(lang.t("background.quit_glidesend"));
        self.undo.set_text(lang.t("menu_bar.undo"));
        self.redo.set_text(lang.t("menu_bar.redo"));
        self.cut.set_text(lang.t("menu_bar.cut"));
        self.copy.set_text(lang.t("bubble_view.copy"));
        self.paste.set_text(lang.t("common.paste"));
        self.select_all.set_text(lang.t("pick_bar.select_all"));
        self.minimize.set_text(lang.t("menu_bar.minimize"));
        self.zoom.set_text(lang.t("menu_bar.zoom"));
        self.full_screen.set_text(lang.t("menu_bar.full_screen"));
        self.close.set_text(lang.t("common.close"));
    }
}

/// Shows the menu bar and keeps it in the app's language.
pub fn use_menu_bar(app_state: Signal<AppState>) {
    let bar = use_hook(|| match MenuBar::show(app_state.peek().lang) {
        Ok(bar) => Some(std::rc::Rc::new(bar)),
        Err(err) => {
            tracing::warn!("the menu bar could not be made: {err}");
            None
        }
    });
    let lang = use_memo(move || app_state.read().lang);
    use_effect(move || {
        let lang = lang();
        if let Some(bar) = &bar {
            bar.set_lang(lang);
        }
    });
}
