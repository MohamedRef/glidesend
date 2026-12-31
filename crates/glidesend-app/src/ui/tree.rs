//! Folders in a chat: the tree of a folder's files and the files of a message.

use super::*;

/// One row of files sent with their folders, drawn as a tree: a folder with what it holds, or
/// a file, and how deep it sits.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum TreeRow {
    Folder {
        /// Its place in the send ("Trip/day 1"), which also keys the row.
        path: String,
        name: String,
        depth: usize,
        /// The files anywhere under it: how many, their ids, their sizes, and how much moved.
        ids: Vec<String>,
        size: u64,
        moved: u64,
        done: bool,
        /// Where it was saved, once a file under it was.
        saved: Option<PathBuf>,
    },
    File {
        file: TransferFile,
        name: String,
        depth: usize,
    },
}

impl TreeRow {
    /// The file on this row; `None` for a folder.
    pub(super) fn file_id(&self) -> Option<&str> {
        match self {
            TreeRow::Folder { .. } => None,
            TreeRow::File { file, .. } => Some(&file.id),
        }
    }

    pub(super) fn key(&self) -> String {
        match self {
            TreeRow::Folder { path, .. } => format!("d:{path}"),
            TreeRow::File { file, .. } => format!("f:{}", file.id),
        }
    }

    pub(super) fn depth(&self) -> usize {
        match self {
            TreeRow::Folder { depth, .. } | TreeRow::File { depth, .. } => *depth,
        }
    }

    /// How far in the row is drawn: deeper levels than [`TREE_DEPTH_DRAWN`] step in no further.
    pub(super) fn drawn_depth(&self) -> usize {
        self.depth().min(TREE_DEPTH_DRAWN)
    }

    /// The folder this row is in or is ("Trip/day 1"; "" for a file outside any folder).
    pub(super) fn path(&self) -> &str {
        match self {
            TreeRow::Folder { path, .. } => path,
            TreeRow::File { file, .. } => file.name.rsplit_once('/').map_or("", |(dir, _)| dir),
        }
    }
}

/// A folder of the tree while it is built: its subfolders and files (by index), in the order
/// they were sent.
#[derive(Default)]
pub(super) struct TreeNode {
    pub(super) name: String,
    pub(super) path: String,
    pub(super) folders: Vec<TreeNode>,
    pub(super) files: Vec<usize>,
}

impl TreeNode {
    pub(super) fn all_files(&self, into: &mut Vec<usize>) {
        for folder in &self.folders {
            folder.all_files(into);
        }
        into.extend(&self.files);
    }
}

/// Files sent with their folders ("Trip/day 1/beach.jpg") as the tree they came from: each
/// folder followed by what is in it, folders before files, in the order they were sent. `None`
/// when no file sits in a folder: the plain list shows those.
pub(super) fn file_tree(files: &[TransferFile]) -> Option<Vec<TreeRow>> {
    if !files.iter().any(|f| f.name.contains('/')) {
        return None;
    }
    let mut root = TreeNode::default();
    for (i, f) in files.iter().enumerate() {
        let parts: Vec<&str> = f.name.split('/').filter(|p| !p.is_empty()).collect();
        let Some((_, dirs)) = parts.split_last() else {
            continue;
        };
        let mut node = &mut root;
        for dir in dirs {
            let at = match node.folders.iter().position(|n| n.name == *dir) {
                Some(at) => at,
                None => {
                    let path = if node.path.is_empty() {
                        (*dir).to_string()
                    } else {
                        format!("{}/{dir}", node.path)
                    };
                    node.folders.push(TreeNode { name: (*dir).to_string(), path, ..TreeNode::default() });
                    node.folders.len() - 1
                }
            };
            node = &mut node.folders[at];
        }
        node.files.push(i);
    }
    let mut rows = Vec::new();
    tree_rows(&root, 0, files, &mut rows);
    Some(rows)
}

pub(super) fn tree_rows(node: &TreeNode, depth: usize, files: &[TransferFile], rows: &mut Vec<TreeRow>) {
    for folder in &node.folders {
        let mut under = Vec::new();
        folder.all_files(&mut under);
        let under: Vec<&TransferFile> = under.into_iter().map(|i| &files[i]).collect();
        // A saved file's folder is as many steps up as the file sits below this folder.
        let saved = under.iter().find_map(|f| {
            let below =
                f.name.strip_prefix(folder.path.as_str())?.split('/').filter(|p| !p.is_empty()).count();
            if let Some(path) = &f.saved_path {
                return path.ancestors().nth(below).map(Path::to_path_buf);
            }
            // A sent file: the folder it was picked in, unless it goes on from a copy elsewhere.
            let picked = Path::new(f.origin.as_deref()?).ancestors().nth(below)?;
            picked.ends_with(&folder.path).then(|| picked.to_path_buf())
        });
        rows.push(TreeRow::Folder {
            path: folder.path.clone(),
            name: folder.name.clone(),
            depth,
            ids: under.iter().map(|f| f.id.clone()).collect(),
            size: under.iter().map(|f| f.size).sum(),
            moved: under.iter().map(|f| if f.finished { f.size } else { f.transferred.min(f.size) }).sum(),
            done: under.iter().all(|f| f.finished),
            saved,
        });
        tree_rows(folder, depth + 1, files, rows);
    }
    for &i in &node.files {
        let file = files[i].clone();
        let name = file.name.rsplit('/').next().unwrap_or(&file.name).to_string();
        rows.push(TreeRow::File { file, name, depth });
    }
}

/// How deep a bubble draws the tree (0 is the top), and how many rows at most.
pub(super) const TREE_DEPTH_SHOWN: usize = 2;

pub(super) const TREE_ROWS_SHOWN: usize = 8;

/// The rows a bubble shows, and how many files are left for the whole tree's window.
pub(super) fn tree_in_bubble(rows: &[TreeRow]) -> (Vec<TreeRow>, usize) {
    let top: Vec<TreeRow> =
        rows.iter().filter(|r| r.depth() <= TREE_DEPTH_SHOWN).take(TREE_ROWS_SHOWN).cloned().collect();
    let files = |rows: &[TreeRow]| rows.iter().filter(|r| matches!(r, TreeRow::File { .. })).count();
    let hidden = files(rows) - files(&top);
    (top, hidden)
}

/// The window's title: the one folder sent, else how many files.
pub(super) fn tree_window_title(rows: &[TreeRow], count: usize, lang: UiLang) -> String {
    let mut tops = rows.iter().filter(|r| r.depth() == 0);
    match (tops.next(), tops.next()) {
        (Some(TreeRow::Folder { name, .. }), None) => name.clone(),
        _ => files_count(count, lang),
    }
}

pub(super) fn files_count(count: usize, lang: UiLang) -> String {
    lang.plural("common.n_files", count as u64, &[])
}

pub(super) fn files_summary(count: usize, size: u64, lang: UiLang) -> String {
    format!("{} · {}", files_count(count, lang), format_size(size))
}

/// A row of the tree: a file (as in the plain list, by its own name), or a folder with how
/// many files it holds. While a request waits, tapping a folder leaves all its files out or
/// takes them all; a saved folder opens; in the whole tree's window (`folded`) it folds.
#[component]
pub(super) fn TreeLine(
    app_state: Signal<AppState>,
    row: TreeRow,
    running: bool,
    lang: UiLang,
    #[props(default)] left_out: Option<Signal<HashSet<String>>>,
    /// In the whole tree's window: whether this folder is folded, and what folds it.
    #[props(default)]
    folded: Option<bool>,
    #[props(default)] on_fold: Option<EventHandler<()>>,
    /// The tree lines beside the row, as [`tree_guides`] gives them.
    #[props(default)]
    guides: Vec<bool>,
    /// The words a search found the message by (folded), to mark names; empty for none.
    #[props(default)]
    lit: String,
) -> Element {
    let indent = format!("margin-inline-start: {}px;", row.drawn_depth() * TREE_STEP);
    let lines = guide_lines(&guides);
    let body = match row {
        TreeRow::File { file, name, .. } => rsx! {
            FileLine {
                app_state,
                left_out: if file.finished { None } else { left_out },
                f: file,
                label: Some(name),
                style: indent,
                running,
                lang,
                lit,
            }
        },
        TreeRow::Folder { path, name, ids, size, moved, done, saved, .. } => {
            let count = ids.len();
            let out = left_out.is_some_and(|s| {
                let s = s.read();
                ids.iter().all(|id| s.contains(id))
            });
            let pct = if size > 0 { (moved as f64 * 100.0 / size as f64).clamp(0.0, 100.0) } else { 0.0 };
            let openable = saved.is_some() && left_out.is_none() && on_fold.is_none();
            let class = match (left_out.is_some(), out, openable) {
                (true, true, _) => "file-line folder-line choosable left-out",
                (true, false, _) => "file-line folder-line choosable",
                (false, _, true) => "file-line folder-line openable",
                _ if on_fold.is_some() => "file-line folder-line choosable",
                _ => "file-line folder-line",
            };
            let summary = files_summary(count, size, lang);
            rsx! {
                div {
                    class,
                    style: indent,
                    title: "{path}",
                    role: row_role(left_out.is_some(), openable || on_fold.is_some()),
                    tabindex: (left_out.is_some() || openable || on_fold.is_some()).then_some("0"),
                    "aria-checked": left_out.is_some().then_some(if out { "false" } else { "true" }),
                    onclick: move |_| {
                        if let Some(mut set) = left_out {
                            let mut set = set.write();
                            if out {
                                for id in &ids {
                                    set.remove(id);
                                }
                            } else {
                                set.extend(ids.iter().cloned());
                            }
                        } else if let Some(on_fold) = on_fold {
                            on_fold.call(());
                        } else if let Some(folder) = &saved {
                            show_folder(app_state, std::slice::from_ref(folder), lang);
                        }
                    },
                    if let Some(folded) = folded {
                        button {
                            class: if folded { "tree-fold flip-rtl" } else { "tree-fold open" },
                            "aria-label": if folded { tr(lang, "tree_line.open_the_folder") } else { tr(lang, "tree_line.fold_the_folder") },
                            "aria-expanded": if folded { "false" } else { "true" },
                            onclick: move |ev| {
                                ev.stop_propagation();
                                if let Some(on_fold) = on_fold {
                                    on_fold.call(());
                                }
                            },
                            Icon { name: Ic::ChevronForward, size: 18 }
                        }
                    }
                    span { class: "file-icon folder-icon",
                        Icon { name: Ic::Folder, size: 22 }
                    }
                    span { class: "file-body",
                        span { class: "file-name", dir: "auto", "{name}" }
                        span { class: "file-size", "{summary}" }
                        if running && !done {
                            span { class: "progress-bar thin", "aria-hidden": "true",
                                span { class: "progress-bar-fill", style: "width: {pct:.1}%;" }
                            }
                        }
                    }
                    if done {
                        span { class: "file-done",
                            Icon { name: Ic::CheckCircle, size: 16 }
                        }
                    }
                    if left_out.is_some() {
                        span { class: if out { "file-check off" } else { "file-check" },
                            Icon { name: if out { Ic::Close } else { Ic::CheckCircle }, size: 18 }
                        }
                    }
                }
            }
        }
    };
    rsx! {
        div { class: "tree-branch",
            for (n , (class , style)) in lines.into_iter().enumerate() {
                span { key: "{n}", class, style, "aria-hidden": "true" }
            }
            {body}
        }
    }
}

/// What a file's or folder's row is to a screen reader and the keyboard: a tick box while files
/// are chosen, a button where a tap opens or folds it. It holds buttons and players of its own, so
/// it cannot be a `button`; AppShell presses it with Enter and Space.
fn row_role(choosing: bool, pressed: bool) -> Option<&'static str> {
    match (choosing, pressed) {
        (true, _) => Some("checkbox"),
        (false, true) => Some("button"),
        (false, false) => None,
    }
}

/// How far each level of the tree steps in, in CSS pixels.
pub(super) const TREE_STEP: usize = 18;

/// The deepest level drawn further in; deeper rows line up with it.
pub(super) const TREE_DEPTH_DRAWN: usize = 8;

/// The tree lines beside each row of a tree drawn from `depths` (the rows' levels, in order):
/// for every level above a row, whether a line goes on down past it to a later row at that
/// level. The last entry is the row's own branch: on when a sibling comes after it (├), off when
/// it is the last (└).
pub(super) fn tree_guides(depths: &[usize]) -> Vec<Vec<bool>> {
    depths
        .iter()
        .enumerate()
        .map(|(k, &depth)| {
            (0..depth)
                .map(|level| depths[k + 1..].iter().find(|&&later| later <= level + 1) == Some(&(level + 1)))
                .collect()
        })
        .collect()
}

/// The spans that draw one row's lines: a line on down at each level above it where the tree
/// goes on, then the branch to the row itself, with a rounded corner when it is the last.
pub(super) fn guide_lines(guides: &[bool]) -> Vec<(&'static str, String)> {
    let Some((goes_on, above)) = guides.split_last() else {
        return Vec::new();
    };
    let at = |level: usize| format!("inset-inline-start: {}px;", level * TREE_STEP + TREE_STEP / 2);
    let mut lines: Vec<(&'static str, String)> =
        above.iter().enumerate().filter(|(_, on)| **on).map(|(level, _)| ("tree-guide", at(level))).collect();
    let own = above.len();
    if *goes_on {
        lines.push(("tree-guide", at(own)));
        lines.push(("tree-elbow", at(own)));
    } else {
        lines.push(("tree-guide tree-end", at(own)));
    }
    lines
}

/// Where received files were saved, the short way, and the whole path: "Download › GlideSend"
/// on a phone, "Downloads" or "Documents › Work" in a computer's home folder, else the path.
/// Files that went to different folders (photos to the gallery) name each; past two, a count.
pub(super) fn saved_places(files: &[TransferFile], home: Option<&Path>) -> Option<(String, String)> {
    let mut places: Vec<PathBuf> = Vec::new();
    for f in files {
        // The folder the sent item went into: above the file by as many levels as its name has.
        let levels = f.name.split('/').count();
        if let Some(dir) = f.saved_path.as_deref().and_then(|p| p.ancestors().nth(levels)) {
            if !places.iter().any(|p| p == dir) {
                places.push(dir.to_path_buf());
            }
        }
    }
    let short: Vec<String> = places.iter().map(|p| short_place(p, home)).collect();
    let full = places.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
    let place = match short.as_slice() {
        [] => return None,
        [one] => one.clone(),
        [one, two] => format!("{one}, {two}"),
        [one, rest @ ..] => format!("{one} +{}", rest.len()),
    };
    Some((place, full))
}

/// The part of a path below the phone's storage: /storage/emulated/0, or another number for a
/// work profile or a second user of the phone.
fn on_phone_storage(dir: &Path) -> Option<&Path> {
    if let Ok(rest) = dir.strip_prefix("/sdcard") {
        return Some(rest);
    }
    let mut parts = dir.strip_prefix("/storage/emulated").ok()?.components();
    parts.next()?.as_os_str().to_str()?.parse::<u32>().ok()?;
    Some(parts.as_path())
}

/// A folder named from the phone's storage or the home folder down, its parts joined by "›".
pub(super) fn short_place(dir: &Path, home: Option<&Path>) -> String {
    let rest = on_phone_storage(dir)
        .or_else(|| home.and_then(|home| dir.strip_prefix(home).ok()))
        .filter(|rest| !rest.as_os_str().is_empty());
    match rest {
        Some(rest) => rest.iter().map(|part| part.to_string_lossy()).collect::<Vec<_>>().join(" › "),
        None => dir.display().to_string(),
    }
}

/// A row of the whole tree's window: its key, whether it is a folded folder, what folds it.
pub(super) type ShownRow = (String, Option<bool>, Option<EventHandler<()>>, TreeRow, Vec<bool>);

/// The whole tree of a folder send, in a window that scrolls; folders fold with their arrow.
#[component]
pub(super) fn TreeDialog(
    app_state: Signal<AppState>,
    rows: Vec<TreeRow>,
    title: String,
    summary: String,
    running: bool,
    lang: UiLang,
    #[props(default)] left_out: Option<Signal<HashSet<String>>>,
    mut open: Signal<bool>,
) -> Element {
    let mut folded = use_signal(HashSet::<String>::new);
    let drawn = use_signal(|| ROWS_PAGE);
    // The files a request asks about, to take or leave out all at once.
    let asked: Vec<String> = rows
        .iter()
        .filter_map(|r| match r {
            TreeRow::File { file, .. } if !file.finished => Some(file.id.clone()),
            _ => None,
        })
        .collect();
    let shut = folded.read().clone();
    // A row under a folded folder is not shown.
    let shown: Vec<ShownRow> = rows
        .into_iter()
        .filter(|r| {
            let path = r.path();
            !shut.iter().any(|f| {
                let inside = path.strip_prefix(f.as_str()).is_some_and(|rest| rest.starts_with('/'));
                let is_it = matches!(r, TreeRow::File { .. }) && path == f;
                inside || is_it
            })
        })
        .map(|row| {
            let fold = match &row {
                TreeRow::Folder { path, .. } => {
                    let path = path.clone();
                    let is_folded = shut.contains(&path);
                    let fold = EventHandler::new(move |_| {
                        let mut set = folded.write();
                        if !set.remove(&path) {
                            set.insert(path.clone());
                        }
                    });
                    (Some(is_folded), Some(fold))
                }
                TreeRow::File { .. } => (None, None),
            };
            (row.key(), fold.0, fold.1, row, Vec::new())
        })
        .collect();
    let mut shown = shown;
    let guides = tree_guides(&shown.iter().map(|r| r.3.drawn_depth()).collect::<Vec<_>>());
    for (row, g) in shown.iter_mut().zip(guides) {
        row.4 = g;
    }
    let row_count = shown.len();
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog tree-dialog", role: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "tree-head",
                    span { class: "file-icon folder-icon", Icon { name: Ic::Folder, size: 22 } }
                    span { class: "file-body",
                        span { class: "dialog-title", "{title}" }
                        span { class: "file-size", "{summary}" }
                    }
                    if let Some(left_out) = left_out {
                        TakeAll { ids: asked, left_out, lang }
                    }
                }
                div { class: "tree-list",
                    for (key, is_folded, on_fold, row, guides) in shown.into_iter().take(drawn()) {
                        TreeLine {
                            key: "{key}",
                            guides,
                            app_state,
                            folded: is_folded,
                            on_fold,
                            row,
                            running,
                            lang,
                            left_out,
                        }
                    }
                    if row_count > drawn() {
                        MoreRows { key: "more-{drawn}", shown: drawn, page: ROWS_PAGE, lang }
                    }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.close")} }
                }
            }
        }
    }
}

#[component]
pub(super) fn FileLine(
    app_state: Signal<AppState>,
    f: TransferFile,
    running: bool,
    lang: UiLang,
    /// While a request waits: the files left out, which a tap on this line toggles.
    #[props(default)]
    left_out: Option<Signal<HashSet<String>>>,
    /// The name shown, when not the file's whole name (in a folder tree, its own name).
    #[props(default)]
    label: Option<String>,
    /// Its indent in a folder tree.
    #[props(default)]
    style: String,
    /// The words a search found it by (folded), to mark its name; empty for none.
    #[props(default)]
    lit: String,
) -> Element {
    let pct = if f.size > 0 { (f.transferred as f64 * 100.0 / f.size as f64).clamp(0.0, 100.0) } else { 0.0 };
    let icon = icon_for_name(&f.name);
    let openable = opens_on_tap(&f);
    let tapped = f.clone();
    let out = left_out.is_some_and(|s| s.read().contains(&f.id));
    let file_id = f.id.clone();
    let class = match (left_out.is_some(), out, openable) {
        (true, true, _) => "file-line choosable left-out",
        (true, false, _) => "file-line choosable",
        (false, _, true) => "file-line openable",
        _ => "file-line",
    };
    let shown_name = label.unwrap_or_else(|| f.name.clone());
    let found = crate::state::found_in(&f.name, &lit);
    let thumb = use_thumbnail(app_state, &f);
    let video = crate::thumbs::visual(&f.name) == Some(crate::thumbs::Visual::Video);
    // A voice message or other audio file plays here: read once the play button is pressed.
    let voice_place = crate::voice::playable(&f.name)
        .then(|| f.finished && f.text.is_none() && f.size <= crate::voice::MOST_PLAYED)
        .filter(|ok| *ok)
        .and_then(|_| f.place());
    let is_voice = voice_place.is_some();
    let sound = use_sound(app_state, voice_place, f.name.clone(), f.size);
    rsx! {
        div {
            class,
            style,
            title: "{f.name}",
            role: row_role(left_out.is_some(), openable),
            tabindex: (left_out.is_some() || openable).then_some("0"),
            "aria-checked": left_out.is_some().then_some(if out { "false" } else { "true" }),
            onclick: move |_| {
                if let Some(mut set) = left_out {
                    let mut set = set.write();
                    if !set.remove(&file_id) {
                        set.insert(file_id.clone());
                    }
                } else if openable {
                    open_file(app_state, &tapped, lang);
                }
            },
            if is_voice {
                button {
                    class: "file-icon voice-play",
                    title: tr(lang, "file_line.play"),
                    "aria-label": tr(lang, "file_line.play"),
                    "aria-pressed": if (sound.now)().on { "true" } else { "false" },
                    onclick: move |ev| {
                        ev.stop_propagation();
                        sound.toggle(app_state, lang);
                    },
                    Icon { name: if (sound.now)().on { Ic::Pause } else { Ic::Play }, size: 22 }
                }
            } else if let Some(src) = thumb {
                span { class: "file-icon has-thumb",
                    img {
                        class: "file-thumb",
                        src,
                        alt: "",
                        draggable: "false",
                    }
                    if video {
                        span { class: "thumb-play", "aria-hidden": "true",
                            Icon { name: Ic::Play, size: 14 }
                        }
                    }
                }
            } else {
                span { class: "file-icon",
                    Icon { name: icon, size: 22 }
                }
            }
            span { class: "file-body",
                span { class: if found { "file-name find-hit" } else { "file-name" }, dir: "auto", "{shown_name}" }
                span { class: "file-size", "{format_size(f.size)}" }
                if is_voice {
                    SoundBar { app_state, sound, name: f.name.clone() }
                }
                if running && !f.finished {
                    span { class: "progress-bar thin", "aria-hidden": "true",
                        span { class: "progress-bar-fill", style: "width: {pct:.1}%;" }
                    }
                }
            }
            if f.finished {
                span { class: "file-done",
                    Icon { name: Ic::CheckCircle, size: 16 }
                }
            }
            if left_out.is_some() {
                span { class: if out { "file-check off" } else { "file-check" },
                    Icon { name: if out { Ic::Close } else { Ic::CheckCircle }, size: 18 }
                }
            }
        }
    }
}

/// The thumbnail of a finished photo or video, once made (see thumbs.rs); `None` until then, and
/// for every other file.
pub(super) fn use_thumbnail(app_state: Signal<AppState>, f: &TransferFile) -> Option<String> {
    let place = crate::thumbs::place(f);
    let name = f.name.clone();
    let mut wanted = use_signal(|| place.clone());
    if *wanted.peek() != place {
        wanted.set(place.clone());
    }
    let made = use_resource(move || {
        let name = name.clone();
        async move {
            let place = wanted()?;
            let (config_dir, folders) = {
                let st = app_state.peek();
                (st.config_dir.clone(), st.save_folders())
            };
            crate::thumbs::thumbnail(place, name, config_dir, folders).await
        }
    });
    let shown = made.read().clone().flatten();
    shown
}

/// An audio file in a chat: what the page needs to play it, and where it is.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Sound {
    /// Where it is read from; changes when a message's file does.
    place: Signal<Option<(String, String)>>,
    /// Read once Play is pressed.
    src: Signal<Option<String>>,
    page: Signal<Option<document::Eval>>,
    pub(super) now: Signal<crate::voice::Playing>,
    shape: Signal<Option<crate::voice::Shape>>,
    speed: Signal<f64>,
    reading: Signal<bool>,
}

/// The sound of a file row. The shape of a voice message is read at once, of a long song once it
/// plays.
fn use_sound(app_state: Signal<AppState>, place: Option<String>, name: String, size: u64) -> Sound {
    let place = place.map(|p| (p, name));
    let mut sound = Sound {
        place: use_signal(|| place.clone()),
        src: use_signal(|| None),
        page: use_signal(|| None),
        now: use_signal(crate::voice::Playing::default),
        shape: use_signal(|| None),
        speed: use_signal(|| 1.0),
        reading: use_signal(|| false),
    };
    if *sound.place.peek() != place {
        sound.place.set(place);
    }
    use_effect(move || {
        let Some((place, name)) = (sound.place)() else { return };
        if sound.shape.peek().is_some() {
            return;
        }
        if let Some(known) = crate::voice::known_shape(&place) {
            sound.shape.set(Some(known));
        } else if crate::voice::drawn_early(&name, size) {
            spawn(async move {
                let Ok(_turn) = crate::voice::READING.acquire().await else { return };
                let folders = app_state.peek().save_folders();
                if let Some(url) = crate::voice::data_url(place.clone(), name, folders).await {
                    sound.read_shape(place, url).await;
                }
            });
        }
    });
    sound
}

impl Sound {
    async fn read_shape(mut self, place: String, url: String) {
        let mut page = document::eval(crate::voice::WAVE);
        if page.send(crate::voice::BARS).and_then(|()| page.send(url)).is_err() {
            return;
        }
        if let Ok(Some(shape)) = page.recv::<Option<crate::voice::Shape>>().await {
            crate::voice::remember_shape(place, shape.clone());
            self.shape.set(Some(shape));
        }
    }

    /// Play or Pause; the first Play reads the file.
    fn toggle(mut self, mut app_state: Signal<AppState>, lang: UiLang) {
        if let Some(page) = self.page.peek().as_ref() {
            let _ = page.send("toggle");
            return;
        }
        let Some((place, name)) = self.place.peek().clone() else { return };
        if *self.reading.peek() {
            return;
        }
        self.reading.set(true);
        spawn(async move {
            let folders = app_state.peek().save_folders();
            let url = crate::voice::data_url(place.clone(), name, folders).await;
            self.reading.set(false);
            let Some(url) = url else {
                app_state.write().status_banner = Some(tr(lang, "file_line.could_not_play_it").to_string());
                return;
            };
            if self.shape.peek().is_none() && url.len() as u64 <= crate::voice::MOST_DRAWN * 4 / 3 {
                let url = url.clone();
                spawn(async move { self.read_shape(place, url).await });
            }
            // [`SoundBar`] draws the player and starts it.
            self.src.set(Some(url));
        });
    }

    fn length(self) -> f64 {
        let told = (self.now)().length;
        // The page does not know the length of some recordings until they were played through.
        if told > 0.0 {
            told
        } else {
            self.shape.read().as_ref().map_or(0.0, |s| s.length)
        }
    }

    /// How much of it played, 0 to 1.
    fn part(self) -> f64 {
        let length = self.length();
        if length > 0.0 {
            ((self.now)().at / length).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// The shape of a sound under its file's name, filled as far as it played; dragging it goes to
/// that place. Beside it the time and, once it played, the speed.
#[component]
fn SoundBar(app_state: Signal<AppState>, sound: Sound, name: String) -> Element {
    let id = use_hook(|| format!("voice-{}", uuid::Uuid::new_v4()));
    let wide = crate::voice::BARS * 4;
    let bars = crate::voice::bars_path(sound.shape.read().as_ref());
    let (part, length, now) = (sound.part(), sound.length(), (sound.now)());
    let started = sound.src.read().is_some();
    let time = if now.at > 0.0 { crate::voice::clock(now.at) } else { crate::voice::clock(length) };
    let speed = (sound.speed)();
    let runs = id.clone();
    let mut sound_now = sound.now;
    let mut sound_page = sound.page;
    let mut sound_speed = sound.speed;
    let mut banner = app_state;
    rsx! {
        span { class: "voice-bar", onclick: move |ev| ev.stop_propagation(),
            span { class: "voice-wave",
                svg { view_box: "0 0 {wide} 28", preserve_aspect_ratio: "none", "aria-hidden": "true",
                    path { d: "{bars}" }
                }
                svg {
                    class: "played",
                    style: "clip-path: inset(0 {(1.0 - part) * 100.0:.2}% 0 0);",
                    view_box: "0 0 {wide} 28",
                    preserve_aspect_ratio: "none",
                    "aria-hidden": "true",
                    path { d: "{bars}" }
                }
                if started {
                    input {
                        r#type: "range",
                        min: "0",
                        max: "1000",
                        value: "{(part * 1000.0).round()}",
                        "aria-label": "{name}",
                        "aria-valuetext": "{crate::voice::clock(now.at)} / {crate::voice::clock(length)}",
                        oninput: move |ev| {
                            if let (Ok(to), Some(page)) = (ev.value().parse::<f64>(), sound.page.peek().as_ref()) {
                                let _ = page.send(format!("seek:{}/{length}", to / 1000.0));
                            }
                        },
                    }
                }
            }
            span { class: "voice-time", if length > 0.0 || now.at > 0.0 { "{time}" } }
            if started {
                button {
                    class: "voice-speed",
                    onclick: move |_| {
                        let next = if speed < 1.25 { 1.5 } else if speed < 1.75 { 2.0 } else { 1.0 };
                        sound_speed.set(next);
                        if let Some(page) = sound.page.peek().as_ref() {
                            let _ = page.send(format!("speed:{next}"));
                        }
                    },
                    "{speed}×"
                }
            }
            if let Some(src) = (sound.src)() {
                audio {
                    id: "{id}",
                    class: "voice-audio",
                    preload: "auto",
                    src,
                    onmounted: move |_| {
                        let id = runs.clone();
                        let mut page = document::eval(crate::voice::PLAYER);
                        let _ = page.send(id);
                        sound_page.set(Some(page));
                        spawn(async move {
                            while let Ok(told) = page.recv::<crate::voice::Playing>().await {
                                if told.failed {
                                    let lang = banner.peek().lang;
                                    banner.write().status_banner =
                                        Some(tr(lang, "file_line.could_not_play_it").to_string());
                                }
                                sound_now.set(told);
                            }
                        });
                    },
                }
            }
        }
    }
}
