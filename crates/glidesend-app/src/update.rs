//! Settings checks GitHub on demand, or on the schedule the user enables.
//! Store-managed copies never use this updater. Download and install are separate user actions.
//!
//! The release file for this device is chosen by the end of its name, downloaded into the private
//! folder (`updates/`) and checked against the SHA-256 that GitHub publishes for it; a file that
//! does not match, or has no SHA-256, is never used. Then:
//! - Android hands the APK to the system installer (`Updater.kt`), which first checks that it is
//!   GlideSend signed with the same key.
//! - macOS opens the disk image, checks that the app in it is signed with the same certificate as
//!   the running one (its designated requirement), puts it in place of the running app once that
//!   has quit, and opens it.
//! - Windows (portable ZIP) and Linux (portable tarball) put the new files in place of their own.
//!   A running program's files can be renamed but not overwritten on Windows, so each file that is
//!   replaced is first put aside, and deleted at the next start ([`remove_old_files`]). An
//!   AppImage replaces itself. The new GlideSend starts, waits for this one to end
//!   ([`wait_for_earlier`]), and this one quits.
//! - Linux installed from a .deb or .rpm downloads that package and opens it in the system's
//!   installer, which asks for the password.
//!
//! Anywhere else, or when a step fails, the release page opens in the browser instead.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

pub mod transfer;
use transfer::Outcome;

/// The page of the latest release, for the browser.
pub const RELEASE_PAGE: &str = "https://github.com/MohamedRef/glidesend/releases/latest";

/// GitHub's description of the latest release (drafts and pre-releases are never "latest").
const LATEST_RELEASE: &str = "https://api.github.com/repos/MohamedRef/glidesend/releases/latest";

/// The folder in the private config folder that downloads go to (Android's FileProvider serves
/// `files/glidesend/updates/` to the installer).
pub const UPDATES_DIR: &str = "updates";

/// The variable a new GlideSend finds the process id of the one it replaces in.
const WAIT_FOR: &str = "GLIDESEND_WAIT_FOR";

/// A release newer than this build.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// "1.0.0".
    pub version: String,
    /// Release notes, including the download table, as GitHub Markdown.
    pub notes: String,
    /// The release's page.
    pub page: String,
    /// The file for this device, when there is one and this build can put it in place.
    pub file: Option<ReleaseFile>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseFile {
    pub name: String,
    pub url: String,
    /// Alternate GitHub asset API for networks where the browser download link drops out.
    pub asset_id: Option<u64>,
    pub size: u64,
    /// Lowercase hex, from GitHub's `digest` ("sha256:…").
    pub sha256: Option<String>,
}

impl ReleaseFile {
    fn source(&self, attempt: u8) -> String {
        if let Some(id) = self.asset_id.filter(|_| attempt % 2 == 1) {
            return format!("https://api.github.com/repos/MohamedRef/glidesend/releases/assets/{id}");
        }
        self.url.clone()
    }
}

/// Updater state belongs to the app, so it survives navigation away from Settings.
#[derive(Clone, Debug, PartialEq)]
pub enum View {
    Checking,
    UpToDate,
    Available(Release),
    Downloading {
        release: Release,
        got: u64,
        retry: u8,
    },
    Paused {
        release: Release,
        got: u64,
        interrupted: bool,
    },
    /// Verified download awaiting explicit installation, or a retry after Android permission.
    Ready {
        release: Release,
        file: PathBuf,
        needs_permission: bool,
    },
    Installing(Release),
    /// The system installer has it.
    Handed(Release),
    Failed(Failure),
}

/// Manual and scheduled checks share one gate. An update that was found, paused or downloaded can
/// be asked about again, because a newer one may have come out since; a check that finds the same
/// release brings its saved bytes back. Never during a download or an installation.
pub fn can_check(view: Option<&View>) -> bool {
    !matches!(view, Some(View::Checking | View::Downloading { .. } | View::Installing(_)))
}

/// Whether `view` holds an update that a check that could not reach GitHub must leave in place.
pub fn holds_update(view: Option<&View>) -> bool {
    matches!(view, Some(View::Available(_) | View::Paused { .. } | View::Ready { .. }))
}

pub const LAST_CHECK: &str = "last_update_check";
/// When Android was asked to let GlideSend install its update, until the next start.
pub const ASKED_PERMISSION: &str = "update_asked_permission";
pub static SCHEDULE_CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();
const SCHEDULE: &str = "update_schedule";
const OPENS: &str = "update_launch_count";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schedule {
    Off,
    Daily,
    Weekly,
    EachLaunch,
    ThirdLaunch,
    FourthLaunch,
}

impl Schedule {
    pub const ALL: [Self; 6] =
        [Self::Off, Self::Daily, Self::Weekly, Self::EachLaunch, Self::ThirdLaunch, Self::FourthLaunch];

    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::EachLaunch => "launch",
            Self::ThirdLaunch => "launch3",
            Self::FourthLaunch => "launch4",
        }
    }

    pub fn parse(key: &str) -> Self {
        Self::ALL.into_iter().find(|s| s.key() == key).unwrap_or(Self::Off)
    }

    pub fn load(dir: &Path) -> Self {
        Self::parse(&crate::platform::load_pref(dir, SCHEDULE).unwrap_or_default())
    }

    pub fn save(self, dir: &Path) {
        crate::platform::save_pref(dir, OPENS, "0");
        crate::platform::save_pref(dir, SCHEDULE, self.key());
        SCHEDULE_CHANGED.notify_one();
    }

    /// Called once by the app root, never when a tab mounts or Android resumes an activity.
    pub fn on_launch(self, dir: &Path, offered: bool) -> bool {
        if !offered {
            return false;
        }
        let count = match self {
            Self::EachLaunch => return true,
            Self::ThirdLaunch => 3,
            Self::FourthLaunch => 4,
            _ => return false,
        };
        let previous =
            crate::platform::load_pref(dir, OPENS).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        let next = (previous % count + 1) % count;
        crate::platform::save_pref(dir, OPENS, &next.to_string());
        next == 0
    }

    /// Launch-based policies never start a timer. A clock adjustment cannot postpone a check forever.
    pub fn next_check(self, last: Option<u64>, now: u64) -> Option<std::time::Duration> {
        let interval = match self {
            Self::Daily => 86400u64,
            Self::Weekly => 7 * 86400,
            _ => return None,
        };
        let elapsed = last.and_then(|at| now.checked_sub(at)).unwrap_or(interval);
        Some(std::time::Duration::from_secs(interval.saturating_sub(elapsed)))
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}

pub fn percent(got: u64, size: u64) -> u64 {
    if size == 0 {
        return 0;
    }
    (u128::from(got.min(size)) * 100 / u128::from(size)) as u64
}

/// Why an update could not be checked or put in place.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// GitHub could not be reached, or did not answer as expected.
    NoAnswer,
    /// The download did not match the SHA-256 GitHub gave for it (or GitHub gave none).
    Damaged,
    /// The new version is not signed like this one.
    Signature,
    /// The app's folder cannot be written to, or a file could not be put in place.
    CannotReplace,
    /// Anything else, with a word for the log.
    Other(String),
}

/// What became of an update that was put in place.
#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    /// The new version starts and this one quits now.
    Restarting,
    /// The system installer took it over (Android, a Linux package).
    Handed,
    /// Android first needs the user to allow GlideSend to install apps; then Install again.
    NeedsPermission,
}

/// App stores that keep GlideSend up to date themselves: F-Droid's clients. A copy one of them
/// installed has no Settings › Other › Updates, so that it never updates from GitHub behind the
/// store's back (the APK is the same one, signed with the same key, so it could).
const STORES: &[&str] = &[
    "org.fdroid.fdroid",
    "org.fdroid.basic",
    "org.fdroid.fdroid.privileged",
    "com.looker.droidify",
    "com.machiav3lli.fdroid",
    "eu.bubu1.fdroidclassic",
];

/// Whether `installer`, the package that installed this app, is a store that updates it.
fn store_installs(installer: &str) -> bool {
    STORES.contains(&installer.trim())
}

/// Whether Settings › Other › Updates is offered: not when a store installed GlideSend. Asked of
/// Android once per run.
pub fn offered() -> bool {
    static OFFERED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFFERED.get_or_init(|| {
        let installer = crate::platform::installer();
        let offered = !store_installs(&installer);
        if !offered {
            tracing::info!("installed by {installer}: updates come from there, not from GitHub");
        }
        offered
    })
}

/// How this copy of GlideSend was installed, which decides the file it updates from. Each system
/// meets only its own kinds.
#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)]
pub enum Install {
    Apk,
    /// The app bundle that runs.
    MacApp(PathBuf),
    /// The folder of the portable ZIP.
    WindowsPortable(PathBuf),
    /// The AppImage file that runs.
    AppImage(PathBuf),
    /// The folder of the portable tarball (holding `bin/` and `share/`).
    LinuxPortable(PathBuf),
    /// Installed by the system's package manager: "deb" or "rpm".
    LinuxPackage(&'static str),
    /// A build run from the source tree, or anything else: the release page only.
    Unknown,
}

impl Install {
    /// The end of the name of the release file that fits a device of `arch` and this kind of
    /// install.
    fn file_suffix(&self, arch: &str) -> Option<String> {
        match self {
            Install::Apk => Some(
                match arch {
                    "aarch64" => "-android-arm64v8.apk",
                    "arm" => "-android-arm32v7.apk",
                    "x86_64" => "-android-x64.apk",
                    _ => return None,
                }
                .to_string(),
            ),
            Install::MacApp(_) => Some(format!("-macos-{arch}.dmg").replace("aarch64", "arm64")),
            Install::WindowsPortable(_) => Some(
                match arch {
                    "x86_64" => "-windows-x64-portable.zip",
                    "aarch64" => "-windows-arm64-portable.zip",
                    "x86" => "-windows-x86-portable.zip",
                    _ => return None,
                }
                .to_string(),
            ),
            Install::AppImage(_) => Some(format!("-linux-{arch}.AppImage")),
            Install::LinuxPortable(_) => Some(format!("-linux-{arch}.tar.gz")),
            Install::LinuxPackage(kind) => Some(format!("-linux-{arch}.{kind}")),
            Install::Unknown => None,
        }
    }
}

/// How this copy was installed (see [`Install`]).
pub fn this_install() -> Install {
    if cfg!(target_os = "android") {
        return Install::Apk;
    }
    let Ok(exe) = std::env::current_exe() else {
        return Install::Unknown;
    };
    let exe = plain_path(exe.canonicalize().unwrap_or(exe));
    #[cfg(target_os = "linux")]
    let image = crate::appdir::image();
    #[cfg(not(target_os = "linux"))]
    let image = None;
    install_of(&exe, image)
}

/// `path` without the `\\?\` Windows puts before a full path it worked out: the program started
/// with it would hand it on to the Run key and the Send to shortcut.
pub fn plain_path(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(plain) if plain.as_bytes().get(1) == Some(&b':') => PathBuf::from(plain),
        _ => path,
    }
}

#[cfg(target_os = "macos")]
fn install_of(exe: &Path, _appimage: Option<PathBuf>) -> Install {
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map_or(Install::Unknown, |bundle| Install::MacApp(bundle.to_path_buf()))
}

#[cfg(windows)]
fn install_of(exe: &Path, _appimage: Option<PathBuf>) -> Install {
    // A build of the source tree runs from target\: no release folder to update.
    match exe.parent() {
        Some(dir) if !dir.components().any(|c| c.as_os_str() == "target") => {
            Install::WindowsPortable(dir.to_path_buf())
        }
        _ => Install::Unknown,
    }
}

#[cfg(target_os = "linux")]
fn install_of(exe: &Path, appimage: Option<PathBuf>) -> Install {
    if let Some(image) = appimage {
        return Install::AppImage(image);
    }
    if exe.starts_with("/usr") {
        return if Path::new("/usr/bin/dpkg").exists() {
            Install::LinuxPackage("deb")
        } else if Path::new("/usr/bin/rpm").exists() {
            Install::LinuxPackage("rpm")
        } else {
            Install::Unknown
        };
    }
    match exe.parent() {
        Some(bin) if bin.ends_with("bin") => {
            bin.parent().map_or(Install::Unknown, |root| Install::LinuxPortable(root.to_path_buf()))
        }
        _ => Install::Unknown,
    }
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn install_of(_exe: &Path, _appimage: Option<PathBuf>) -> Install {
    Install::Unknown
}

/// "v1.2.3" or "1.2.3" (a "-beta" or "+build" after it is left out) as numbers.
pub fn parse_version(text: &str) -> Option<[u64; 3]> {
    let core = text.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

/// The release GitHub describes in `json`, with the file for `install` here when there is one.
pub fn release_from(json: &serde_json::Value, install: &Install) -> Option<Release> {
    release_for(json, install, std::env::consts::ARCH)
}

fn release_for(json: &serde_json::Value, install: &Install, arch: &str) -> Option<Release> {
    let tag = json.get("tag_name")?.as_str()?;
    parse_version(tag)?;
    let suffix = install.file_suffix(arch);
    let file = suffix.and_then(|suffix| {
        json.get("assets")?.as_array()?.iter().find_map(|asset| {
            let name = asset.get("name")?.as_str()?;
            let fits = name.to_ascii_lowercase().starts_with("glidesend-") && name.ends_with(&suffix);
            // The name becomes a file name here: nothing that reaches out of the folder.
            if !fits || name.contains(['/', '\\', ':']) || name.starts_with('.') {
                return None;
            }
            let sha256 = asset
                .get("digest")
                .and_then(|d| d.as_str())
                .and_then(|d| d.strip_prefix("sha256:"))
                .filter(|hex| hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()))
                .map(str::to_ascii_lowercase);
            Some(ReleaseFile {
                name: name.to_string(),
                asset_id: asset.get("id").and_then(|id| id.as_u64()),
                url: asset.get("browser_download_url")?.as_str()?.to_string(),
                size: asset.get("size")?.as_u64()?,
                sha256,
            })
        })
    });
    Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        notes: json.get("body").and_then(|b| b.as_str()).unwrap_or_default().trim().to_string(),
        page: json.get("html_url").and_then(|u| u.as_str()).unwrap_or(RELEASE_PAGE).to_string(),
        file,
    })
}

fn http() -> Result<reqwest::Client, Failure> {
    reqwest::Client::builder()
        .https_only(true)
        .read_timeout(std::time::Duration::from_secs(45))
        .user_agent(concat!("GlideSend/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|err| Failure::Other(err.to_string()))
}

/// Asks GitHub for the latest release: `None` when this build is that version or newer.
pub async fn check() -> Result<Option<Release>, Failure> {
    let client = http()?;
    for delay in [1, 3] {
        match check_once(&client).await {
            Err(Failure::NoAnswer) => tokio::time::sleep(std::time::Duration::from_secs(delay)).await,
            result => return result,
        }
    }
    check_once(&client).await
}

/// The release to download when the user asks for `offered`: a newer one that came out since it
/// was found, else `offered` itself. One short question, so a slow GitHub does not hold it up.
pub async fn newest(offered: Release) -> Release {
    let asked = async { check_once(&http()?).await };
    let latest = match tokio::time::timeout(std::time::Duration::from_secs(5), asked).await {
        Ok(Ok(latest)) => latest,
        _ => None,
    };
    newer_of(offered, latest)
}

/// `latest` only when it is newer than `offered` and has a file for this device to download.
fn newer_of(offered: Release, latest: Option<Release>) -> Release {
    match latest {
        Some(latest)
            if parse_version(&latest.version) > parse_version(&offered.version)
                && latest.file.as_ref().is_some_and(|f| f.sha256.is_some()) =>
        {
            tracing::info!("update: {} came out after {}", latest.version, offered.version);
            latest
        }
        _ => offered,
    }
}

async fn check_once(client: &reqwest::Client) -> Result<Option<Release>, Failure> {
    let answer = client
        .get(LATEST_RELEASE)
        .header("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|_| Failure::NoAnswer)?;
    if !answer.status().is_success() {
        tracing::info!("update check: GitHub answered {}", answer.status().as_u16());
        return Err(Failure::NoAnswer);
    }
    let json: serde_json::Value = answer.json().await.map_err(|_| Failure::NoAnswer)?;
    let release = release_from(&json, &this_install()).ok_or(Failure::NoAnswer)?;
    let newer = parse_version(&release.version) > parse_version(env!("CARGO_PKG_VERSION"));
    tracing::info!(
        "update check: the latest is {}{}",
        release.version,
        if newer { ", newer than this build" } else { ", this build is up to date" }
    );
    Ok(newer.then_some(release))
}

/// Installation always requires a separate action, even after restoring a verified package.
pub fn after_download(release: Release, result: Result<Outcome, Failure>) -> View {
    match result {
        Ok(Outcome::Verified(file)) => View::Ready { release, file, needs_permission: false },
        Ok(Outcome::Paused { got, interrupted }) => View::Paused { release, got, interrupted },
        Ok(Outcome::Cancelled) => View::Available(release),
        Err(failure) => View::Failed(failure),
    }
}

/// The user may have continued working for hours before choosing Install.
/// Check the file again on the blocking worker before handing it to the installer.
pub fn verify_download(file: &Path, expected: &ReleaseFile) -> Result<(), Failure> {
    let digest = expected.sha256.as_deref().ok_or(Failure::Damaged)?;
    let mut input = std::fs::File::open(file).map_err(|_| Failure::Damaged)?;
    if input.metadata().map_err(|_| Failure::Damaged)?.len() != expected.size {
        return Err(Failure::Damaged);
    }
    let mut hasher = Sha256::new();
    std::io::copy(&mut input, &mut hasher).map_err(|_| Failure::Damaged)?;
    if format!("{:x}", hasher.finalize()) != digest {
        return Err(Failure::Damaged);
    }
    Ok(())
}

/// Puts the downloaded `file` in place for `install`.
pub fn install(install: &Install, file: &Path) -> Result<Done, Failure> {
    let done = match install {
        Install::Apk => match crate::platform::install_update(file).as_str() {
            "ok" => Ok(Done::Handed),
            "permission" => Ok(Done::NeedsPermission),
            "package" | "signature" => Err(Failure::Signature),
            "unreadable" => Err(Failure::Damaged),
            other => Err(Failure::Other(other.to_string())),
        },
        Install::MacApp(bundle) => install_mac(bundle, file),
        Install::WindowsPortable(dir) => {
            let unpacked = unpack(file)?;
            put_in_place(&unpacked, dir)?;
            restart(&dir.join("glidesend-app.exe"))
        }
        Install::LinuxPortable(root) => {
            let unpacked = unpack(file)?;
            put_in_place(&unpacked, root)?;
            restart(&root.join("bin").join("glidesend-app"))
        }
        Install::AppImage(image) => {
            replace_appimage(file, image)?;
            restart(image)
        }
        Install::LinuxPackage(_) => {
            if open_package(file) {
                Ok(Done::Handed)
            } else {
                Err(Failure::Other("the system installer did not open".into()))
            }
        }
        Install::Unknown => Err(Failure::Other("not an installed copy".into())),
    };
    match &done {
        Ok(done) => tracing::info!("update: {done:?}"),
        Err(failure) => tracing::warn!("update not put in place: {failure:?}"),
    }
    done
}

/// Opens a downloaded .deb or .rpm in the program the desktop opens such files with: the
/// system's software installer.
fn open_package(file: &Path) -> bool {
    cfg!(target_os = "linux")
        && std::process::Command::new("xdg-open").arg(file).stdin(std::process::Stdio::null()).spawn().is_ok()
}

/// Runs `program`, true when it ended well.
fn run(program: &str, args: &[&std::ffi::OsStr]) -> bool {
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The running app's designated requirement ("identifier … and certificate leaf = H\"…\""), when
/// it is signed with a certificate: an ad hoc signature names only its own hash, which no new
/// build can meet.
fn designated_requirement(bundle: &Path) -> Option<String> {
    let out =
        std::process::Command::new("/usr/bin/codesign").arg("-d").arg("-r-").arg(bundle).output().ok()?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let requirement =
        text.lines().find_map(|line| line.trim().strip_prefix("designated => "))?.trim().to_string();
    (!requirement.contains("cdhash")).then_some(requirement)
}

fn install_mac(bundle: &Path, dmg: &Path) -> Result<Done, Failure> {
    let parent = bundle.parent().ok_or(Failure::CannotReplace)?;
    writable(parent)?;
    let requirement = designated_requirement(bundle).ok_or(Failure::Signature)?;
    let mount = dmg.with_extension("mount");
    let _ = std::fs::create_dir_all(&mount);
    if !run(
        "/usr/bin/hdiutil",
        &[
            "attach".as_ref(),
            "-nobrowse".as_ref(),
            "-readonly".as_ref(),
            "-noautoopen".as_ref(),
            "-mountpoint".as_ref(),
            mount.as_os_str(),
            dmg.as_os_str(),
        ],
    ) {
        return Err(Failure::Damaged);
    }
    let staged = parent.join(".GlideSend-update.app");
    let copied = (|| {
        let new_app = std::fs::read_dir(&mount)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "app"))?;
        let test = format!("--test-requirement=={requirement}");
        if !run(
            "/usr/bin/codesign",
            &[
                "--verify".as_ref(),
                "--deep".as_ref(),
                "--strict".as_ref(),
                test.as_ref(),
                new_app.as_os_str(),
            ],
        ) {
            return Some(Err(Failure::Signature));
        }
        let _ = std::fs::remove_dir_all(&staged);
        Some(if run("/usr/bin/ditto", &[new_app.as_os_str(), staged.as_os_str()]) {
            Ok(())
        } else {
            Err(Failure::CannotReplace)
        })
    })();
    run("/usr/bin/hdiutil", &["detach".as_ref(), mount.as_os_str(), "-force".as_ref()]);
    let _ = std::fs::remove_dir(&mount);
    copied.unwrap_or(Err(Failure::Damaged))?;
    // Once this app has quit: the old bundle aside, the new one in its place (the old one back
    // if that fails), then it opens.
    const SWAP: &str = r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done
rm -rf "$2.replaced"
if mv "$2" "$2.replaced"; then
  if mv "$3" "$2"; then rm -rf "$2.replaced"; else mv "$2.replaced" "$2"; fi
fi
open "$2""#;
    let mut shell = std::process::Command::new("/bin/sh");
    // A group of its own: when macOS started GlideSend at login, it ends what is left of
    // GlideSend's group as GlideSend quits, and this shell has not begun by then.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut shell, 0);
    shell
        .arg("-c")
        .arg(SWAP)
        .arg("sh")
        .arg(std::process::id().to_string())
        .arg(bundle)
        .arg(&staged)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|err| Failure::Other(err.to_string()))?;
    Ok(Done::Restarting)
}

/// Fails when nothing can be written in `dir` (an app in a folder only an administrator may change).
fn writable(dir: &Path) -> Result<(), Failure> {
    let probe = dir.join(".glidesend-write-test");
    std::fs::write(&probe, b"").map_err(|_| Failure::CannotReplace)?;
    let _ = std::fs::remove_file(probe);
    Ok(())
}

/// Unpacks a portable ZIP (Windows 10 and later have `tar`, which reads ZIP too) or tarball
/// next to it, and returns the one folder it holds.
fn unpack(archive: &Path) -> Result<PathBuf, Failure> {
    let into = archive.with_extension("unpacked");
    let _ = std::fs::remove_dir_all(&into);
    std::fs::create_dir_all(&into).map_err(|err| Failure::Other(err.to_string()))?;
    let tar = if cfg!(windows) {
        std::env::var_os("SystemRoot")
            .map(|root| PathBuf::from(root).join("System32").join("tar.exe"))
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\tar.exe"))
    } else {
        PathBuf::from("tar")
    };
    // Names within the folder, never the whole path: Windows' tar loses the letters of an account
    // name that the system's code page does not have (an Arabic one on an English Windows).
    let (Some(folder), Some(name), Some(target)) = (archive.parent(), archive.file_name(), into.file_name())
    else {
        return Err(Failure::Damaged);
    };
    let mut command = std::process::Command::new(tar);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let ok = command
        .current_dir(folder)
        .arg("-xf")
        .arg(name)
        .arg("-C")
        .arg(target)
        .stdin(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !ok {
        return Err(Failure::Damaged);
    }
    let mut inside =
        std::fs::read_dir(&into).map_err(|_| Failure::Damaged)?.flatten().filter(|e| e.path().is_dir());
    match (inside.next(), inside.next()) {
        (Some(only), None) => Ok(only.path()),
        _ => Err(Failure::Damaged),
    }
}

/// What an update calls a file it replaces until the next start, and a new one until its turn.
/// Names of its own: `<name>.old` may be a file of the user's.
const REPLACED: &str = ".glidesend-old";
const STAGED: &str = ".glidesend-new";
/// The files put aside, one path a line within the app's folder. The folder may be shared with
/// other programs (`~/.local`), so it is not searched for them.
const REPLACED_LIST: &str = ".glidesend-replaced";

fn with_ending(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(ending);
    path.with_file_name(name)
}

/// Every file under `from` goes to the same place under `to`; a file already there is put aside
/// first, since a running program's files cannot be overwritten on Windows. All of the new files
/// are copied beside their places before the first one changes, and if one then cannot take its
/// place, those that did go back: the app is the old one or the new one, never half of each.
pub fn put_in_place(from: &Path, to: &Path) -> Result<(), Failure> {
    writable(to)?;
    let mut sources = Vec::new();
    collect_files(from, &mut sources).map_err(|_| Failure::Damaged)?;
    let files: Vec<PathBuf> =
        sources.iter().filter_map(|s| s.strip_prefix(from).ok().map(Path::to_path_buf)).collect();
    let staged = files.iter().try_for_each(|file| {
        let place = with_ending(&to.join(file), STAGED);
        if let Some(folder) = place.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let source = from.join(file);
        // On another drive it cannot be renamed.
        std::fs::rename(&source, &place).or_else(|_| std::fs::copy(&source, &place).map(|_| ()))
    });
    let drop_staged = || {
        for file in &files {
            let _ = std::fs::remove_file(with_ending(&to.join(file), STAGED));
        }
    };
    if staged.is_err() {
        drop_staged();
        return Err(Failure::CannotReplace);
    }
    note_replaced(to, &files);
    let mut changed: Vec<(PathBuf, bool)> = Vec::new();
    for file in &files {
        let target = to.join(file);
        let replaces = target.exists();
        let aside = with_ending(&target, REPLACED);
        if replaces {
            let _ = std::fs::remove_file(&aside);
            if std::fs::rename(&target, &aside).is_err() {
                put_back(&changed);
                drop_staged();
                return Err(Failure::CannotReplace);
            }
        }
        changed.push((target.clone(), replaces));
        if std::fs::rename(with_ending(&target, STAGED), &target).is_err() {
            put_back(&changed);
            drop_staged();
            return Err(Failure::CannotReplace);
        }
    }
    Ok(())
}

/// Undoes what [`put_in_place`] changed: new files go, the ones they replaced come back.
fn put_back(changed: &[(PathBuf, bool)]) {
    for (target, replaced) in changed.iter().rev() {
        let _ = std::fs::remove_file(target);
        if *replaced {
            let _ = std::fs::rename(with_ending(target, REPLACED), target);
        }
    }
}

/// Adds `files` to the list of what an update puts aside in `root`.
fn note_replaced(root: &Path, files: &[PathBuf]) {
    let list = root.join(REPLACED_LIST);
    let mut text = std::fs::read_to_string(&list).unwrap_or_default();
    for file in files {
        text.push_str(&file.to_string_lossy());
        text.push('\n');
    }
    let _ = std::fs::write(list, text);
}

fn collect_files(dir: &Path, into: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect_files(&entry.path(), into)?;
        } else if kind.is_file() {
            into.push(entry.path());
        }
    }
    Ok(())
}

/// Deletes the files an update put aside in the app's folder, whose new file is in place.
/// Called at every start; a file still in use stays for the next one.
pub fn remove_old_files() {
    if let Install::WindowsPortable(dir) | Install::LinuxPortable(dir) = this_install() {
        remove_replaced(&dir);
    }
}

fn remove_replaced(root: &Path) {
    // Versions up to 1.3.1 called them `<name>.old`. Of those only GlideSend's own programs are
    // known to be left by an update.
    for own in ["glidesend-app.exe", "glidesend-cli.exe", "bin/glidesend-app", "bin/glidesend-cli"] {
        let program = root.join(own);
        if program.exists() {
            let _ = std::fs::remove_file(with_ending(&program, ".old"));
        }
    }
    let list = root.join(REPLACED_LIST);
    let Ok(text) = std::fs::read_to_string(&list) else {
        return;
    };
    let mut left = String::new();
    for line in text.lines() {
        let file = Path::new(line);
        if !file.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
            continue;
        }
        let target = root.join(file);
        let aside = with_ending(&target, REPLACED);
        if aside.exists() && !(target.exists() && std::fs::remove_file(&aside).is_ok()) {
            left.push_str(line);
            left.push('\n');
        }
    }
    let _ = if left.is_empty() { std::fs::remove_file(&list) } else { std::fs::write(&list, left) };
}

/// The new AppImage in place of the running one: written beside it, then renamed over it.
fn replace_appimage(new: &Path, image: &Path) -> Result<(), Failure> {
    let side = image.with_extension("AppImage.new");
    std::fs::copy(new, &side).map_err(|_| Failure::CannotReplace)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&side, std::fs::Permissions::from_mode(0o755))
            .map_err(|_| Failure::CannotReplace)?;
    }
    std::fs::rename(&side, image).map_err(|_| {
        let _ = std::fs::remove_file(&side);
        Failure::CannotReplace
    })
}

/// Linux, once the system's installer replaced the program under this running one: the new one
/// opens and this one is to quit.
pub fn reopen() -> Result<Done, Failure> {
    let exe = std::env::current_exe().map_err(|err| Failure::Other(err.to_string()))?;
    // The kernel marks a program whose file was replaced.
    let path = exe.to_string_lossy().trim_end_matches(" (deleted)").to_string();
    restart(Path::new(&path))
}

/// Starts the new GlideSend, which waits for this one to end; the caller then quits.
fn restart(program: &Path) -> Result<Done, Failure> {
    let mut command = std::process::Command::new(program);
    command
        .env(WAIT_FOR, std::process::id().to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        command.creation_flags(DETACHED_PROCESS);
    }
    command.spawn().map_err(|err| Failure::Other(err.to_string()))?;
    Ok(Done::Restarting)
}

/// A GlideSend started by an update waits here (up to 20 s) for the one it replaces to end, so
/// that one does not take it for a second copy. Called first thing in `main`.
pub fn wait_for_earlier() {
    let Some(pid) = std::env::var(WAIT_FOR).ok().and_then(|p| p.parse::<u32>().ok()) else {
        return;
    };
    // Called first thing in main, before any other thread reads the environment.
    std::env::remove_var(WAIT_FOR);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::time::Instant::now() < until && still_running(pid) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(unix)]
fn still_running(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

#[cfg(windows)]
fn still_running(pid: u32) -> bool {
    use std::ffi::c_void;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_TIMEOUT: u32 = 0x102;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    // SAFETY: plain calls on a handle this function opens and closes.
    unsafe {
        let process = OpenProcess(SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return false;
        }
        let running = WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
        CloseHandle(process);
        running
    }
}

#[cfg(not(any(unix, windows)))]
fn still_running(_pid: u32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_path_loses_only_the_prefix_programs_do_not_know() {
        let plain = |p: &str| plain_path(PathBuf::from(p));
        assert_eq!(plain(r"\\?\C:\Apps\glidesend-app.exe"), PathBuf::from(r"C:\Apps\glidesend-app.exe"));
        assert_eq!(plain(r"\\?\UNC\nas\apps\a.exe"), PathBuf::from(r"\\?\UNC\nas\apps\a.exe"));
        assert_eq!(plain("/opt/glidesend"), PathBuf::from("/opt/glidesend"));
    }

    #[test]
    fn downloaded_updates_wait_for_user_and_are_verified_again() {
        let file = std::env::temp_dir().join(format!("gs-wait-{}", std::process::id()));
        let data = b"release fixture";
        let expected = ReleaseFile {
            name: "fixture.apk".into(),
            asset_id: None,
            url: "https://example.invalid/fixture.apk".into(),
            size: data.len() as u64,
            sha256: Some(format!("{:x}", Sha256::digest(data))),
        };
        let r = Release {
            version: "2.0.0".into(),
            notes: String::new(),
            page: String::new(),
            file: Some(expected.clone()),
        };
        assert_eq!(after_download(r.clone(), Ok(Outcome::Cancelled)), View::Available(r.clone()));
        assert_eq!(after_download(r.clone(), Err(Failure::NoAnswer)), View::Failed(Failure::NoAnswer));
        std::fs::write(&file, data).unwrap();
        assert!(matches!(
            after_download(r, Ok(Outcome::Verified(file.clone()))),
            View::Ready { needs_permission: false, .. }
        ));
        assert_eq!(verify_download(&file, &expected), Ok(()));
        std::fs::write(&file, vec![0; data.len()]).unwrap();
        assert_eq!(verify_download(&file, &expected), Err(Failure::Damaged));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(verify_download(&file, &expected), Err(Failure::Damaged));
    }

    #[test]
    fn checks_are_opt_in_and_time_intervals_survive_restarts() {
        use std::time::Duration;
        use Schedule::*;
        assert_eq!(Schedule::parse("unknown"), Off);
        for schedule in [Off, EachLaunch, ThirdLaunch, FourthLaunch] {
            assert_eq!(schedule.next_check(None, 100), None);
        }
        assert_eq!(Daily.next_check(None, 100), Some(Duration::ZERO));
        assert_eq!(Daily.next_check(Some(100), 86499), Some(Duration::from_secs(1)));
        assert_eq!(Daily.next_check(Some(100), 86500), Some(Duration::ZERO));
        assert_eq!(Weekly.next_check(Some(100), 86500), Some(Duration::from_secs(6 * 86400)));
        assert_eq!(Weekly.next_check(Some(100), 604900), Some(Duration::ZERO));
        assert_eq!(Daily.next_check(Some(200), 100), Some(Duration::ZERO));
    }

    #[test]
    fn launch_schedules_persist_count_once_and_reset_on_change() {
        use Schedule::*;
        let dir = std::env::temp_dir().join(format!("gs-schedule-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(Schedule::load(&dir), Off);
        for (schedule, interval) in [(EachLaunch, 1), (ThirdLaunch, 3), (FourthLaunch, 4)] {
            schedule.save(&dir);
            for n in 1..=12 {
                assert!(!Schedule::load(&dir).on_launch(&dir, false));
                assert_eq!(Schedule::load(&dir).on_launch(&dir, true), n % interval == 0);
            }
        }
        ThirdLaunch.save(&dir);
        assert!(!ThirdLaunch.on_launch(&dir, true));
        FourthLaunch.save(&dir);
        for _ in 0..3 {
            assert!(!FourthLaunch.on_launch(&dir, true));
        }
        assert!(FourthLaunch.on_launch(&dir, true));
        Off.save(&dir);
        assert!(!Schedule::load(&dir).on_launch(&dir, true));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_found_update_can_be_checked_again_but_not_a_running_one() {
        let r = Release { version: "2.0.0".into(), notes: String::new(), page: String::new(), file: None };
        let ready = View::Ready { release: r.clone(), file: "file".into(), needs_permission: false };
        let paused = View::Paused { release: r.clone(), got: 1, interrupted: true };
        assert!(can_check(None));
        for view in [View::Available(r.clone()), paused, ready] {
            assert!(can_check(Some(&view)));
            assert!(holds_update(Some(&view)));
        }
        for view in [View::UpToDate, View::Failed(Failure::NoAnswer), View::Handed(r.clone())] {
            assert!(can_check(Some(&view)));
            assert!(!holds_update(Some(&view)));
        }
        for view in
            [View::Checking, View::Downloading { release: r.clone(), got: 1, retry: 0 }, View::Installing(r)]
        {
            assert!(!can_check(Some(&view)));
        }
    }

    #[test]
    fn a_download_takes_the_newest_release_that_has_a_file() {
        let release = |version: &str, sha256: Option<&str>| Release {
            version: version.into(),
            notes: String::new(),
            page: String::new(),
            file: Some(ReleaseFile {
                name: format!("GlideSend-{version}.apk"),
                url: String::new(),
                asset_id: None,
                size: 1,
                sha256: sha256.map(str::to_string),
            }),
        };
        let offered = release("1.9.0", Some("a"));
        let newer = release("1.10.0", Some("b"));
        assert_eq!(newer_of(offered.clone(), Some(newer.clone())), newer);
        for latest in [
            None,
            Some(release("1.8.0", Some("c"))),
            Some(release("1.10.0", None)),
            Some(Release { file: None, ..newer }),
        ] {
            assert_eq!(newer_of(offered.clone(), latest), offered);
        }
    }

    #[test]
    fn progress_is_bounded_for_any_declared_size() {
        assert_eq!(percent(0, 0), 0);
        assert_eq!(percent(1_500_000, 3_000_000), 50);
        assert_eq!(percent(u64::MAX, u64::MAX), 100);
        assert_eq!(percent(101, 100), 100);
    }

    #[test]
    fn only_a_store_that_updates_the_app_hides_the_updater() {
        assert!(store_installs("org.fdroid.fdroid"));
        assert!(store_installs("org.fdroid.basic"));
        assert!(store_installs("com.looker.droidify"));
        // Installed by hand, by Obtainium (which follows GitHub), or Android did not say.
        assert!(!store_installs("com.google.android.packageinstaller"));
        assert!(!store_installs("dev.imranr.obtainium"));
        assert!(!store_installs(""));
    }

    #[test]
    fn versions_compare_by_number() {
        assert_eq!(parse_version("v1.0.0"), Some([1, 0, 0]));
        assert_eq!(parse_version("0.5.55"), Some([0, 5, 55]));
        assert_eq!(parse_version("1.2.3-beta.1"), Some([1, 2, 3]));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert!(parse_version("1.0.10") > parse_version("1.0.9"));
        assert!(parse_version("1.0.0") > parse_version("0.99.99"));
    }

    fn sample() -> serde_json::Value {
        let digest = format!("sha256:{}", "AB".repeat(32));
        serde_json::json!({
            "tag_name": "v1.2.0",
            "html_url": "https://github.com/MohamedRef/glidesend/releases/tag/v1.2.0",
            "body": "  - Faster\n",
            "assets": [
                { "name": "GlideSend-1.2.0-android-arm64v8.apk", "size": 10, "digest": digest,
                  "browser_download_url": "https://example.invalid/a.apk" },
                { "name": "glidesend-1.2.0-windows-x64-portable.zip", "size": 20, "digest": null,
                  "browser_download_url": "https://example.invalid/w.zip" },
                { "name": "glidesend-1.2.0-linux-x86_64.AppImage", "size": 30, "digest": "sha1:00",
                  "browser_download_url": "https://example.invalid/l.AppImage" },
                { "name": "glidesend-1.2.0-linux-x86_64.tar.gz.sha256", "size": 1,
                  "browser_download_url": "https://example.invalid/l.sha256" }
            ]
        })
    }

    /// The file is picked by the end of its name; a SHA-256 is kept only in GitHub's form.
    #[test]
    fn the_release_file_fits_the_install() {
        let json = sample();
        let windows = release_for(&json, &Install::WindowsPortable(PathBuf::new()), "x86_64").unwrap();
        assert_eq!(windows.version, "1.2.0");
        assert_eq!(windows.notes, "- Faster");
        let zip = windows.file.unwrap();
        assert_eq!(zip.name, "glidesend-1.2.0-windows-x64-portable.zip");
        assert_eq!(zip.sha256, None);
        // No file for another architecture, nor for a copy that cannot update itself.
        assert_eq!(
            release_for(&json, &Install::WindowsPortable(PathBuf::new()), "aarch64").unwrap().file,
            None
        );
        assert_eq!(release_for(&json, &Install::Unknown, "x86_64").unwrap().file, None);
        // A .sha256 beside the tarball is not the tarball.
        assert_eq!(release_for(&json, &Install::LinuxPortable(PathBuf::new()), "x86_64").unwrap().file, None);
        let image = release_for(&json, &Install::AppImage(PathBuf::new()), "x86_64").unwrap().file.unwrap();
        assert_eq!(image.sha256, None);
        let apk = release_for(&json, &Install::Apk, "aarch64").unwrap().file.unwrap();
        assert_eq!(apk.sha256.as_deref(), Some("ab".repeat(32).as_str()));
        assert_eq!(
            Install::MacApp(PathBuf::new()).file_suffix("aarch64").as_deref(),
            Some("-macos-arm64.dmg")
        );
        assert_eq!(
            Install::MacApp(PathBuf::new()).file_suffix("x86_64").as_deref(),
            Some("-macos-x86_64.dmg")
        );
    }

    /// Files already there are kept aside and removed at the next start; the user's own stay.
    #[test]
    fn new_files_take_the_place_of_the_old() {
        let base = std::env::temp_dir().join(format!("gs_update_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let from = base.join("new");
        let to = base.join("app");
        std::fs::create_dir_all(from.join("share")).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(from.join("glidesend-app.exe"), "new").unwrap();
        std::fs::write(from.join("share").join("icon.png"), "icon").unwrap();
        std::fs::write(to.join("glidesend-app.exe"), "old").unwrap();
        std::fs::write(to.join("notes.txt"), "mine").unwrap();
        std::fs::write(to.join("notes.txt.old"), "mine too").unwrap();
        put_in_place(&from, &to).unwrap();
        assert_eq!(std::fs::read_to_string(to.join("glidesend-app.exe")).unwrap(), "new");
        let aside = to.join("glidesend-app.exe.glidesend-old");
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(to.join("share").join("icon.png")).unwrap(), "icon");
        assert_eq!(std::fs::read_to_string(to.join("notes.txt")).unwrap(), "mine");

        remove_replaced(&to);
        assert!(!aside.exists() && !to.join(REPLACED_LIST).exists());
        assert_eq!(std::fs::read_to_string(to.join("glidesend-app.exe")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(to.join("notes.txt.old")).unwrap(), "mine too");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// An update that cannot finish leaves the app as it was, and another try works.
    #[test]
    fn an_update_that_fails_halfway_puts_the_old_files_back() {
        let base = std::env::temp_dir().join(format!("gs_update_half_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (from, to) = (base.join("new"), base.join("app"));
        let new_files = || {
            std::fs::create_dir_all(&from).unwrap();
            for name in ["a", "b", "c"] {
                std::fs::write(from.join(name), "new").unwrap();
            }
        };
        new_files();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("a"), "old").unwrap();
        std::fs::write(to.join("c"), "old").unwrap();
        // "b" cannot be put aside: a folder with something in it has that name.
        std::fs::write(to.join("b"), "old").unwrap();
        let blocker = to.join("b.glidesend-old");
        std::fs::create_dir_all(blocker.join("x")).unwrap();
        assert_eq!(put_in_place(&from, &to), Err(Failure::CannotReplace));
        for name in ["a", "b", "c"] {
            assert_eq!(std::fs::read_to_string(to.join(name)).unwrap(), "old", "{name}");
            assert!(!to.join(format!("{name}.glidesend-new")).exists(), "{name}");
        }

        std::fs::remove_dir_all(blocker).unwrap();
        new_files();
        put_in_place(&from, &to).unwrap();
        for name in ["a", "b", "c"] {
            assert_eq!(std::fs::read_to_string(to.join(name)).unwrap(), "new", "{name}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn update_requests_reject_http_before_connecting() {
        let err = http().unwrap().get("http://127.0.0.1:1/release").send().await.unwrap_err();
        assert!(err.is_builder());
    }

    #[tokio::test]
    async fn a_file_without_a_sha256_is_never_downloaded() {
        let file = ReleaseFile {
            name: "x.apk".into(),
            asset_id: None,
            url: "https://example.invalid/x".into(),
            size: 1,
            sha256: None,
        };
        let dir = std::env::temp_dir().join(format!("gs_update_dl_{}", std::process::id()));
        let (_tx, rx) = tokio::sync::oneshot::channel();
        assert_eq!(transfer::download(&file, &dir, rx, |_, _| {}).await, Err(Failure::Damaged));
    }

    #[test]
    fn release_keeps_the_download_table_and_can_switch_to_the_asset_api() {
        let mut json = sample();
        json["body"] = "Fixed\n\n## Which file\n| CPU | Mac |\n|---|---|\n| ARM | DMG |".into();
        let file = ReleaseFile {
            name: "a.apk".into(),
            url: "https://github.com/example".into(),
            asset_id: Some(42),
            size: 100,
            sha256: None,
        };
        assert!(release_from(&json, &Install::Unknown).unwrap().notes.contains("| ARM | DMG |"));
        assert_eq!(file.source(0), file.url);
        assert_eq!(file.source(1), "https://api.github.com/repos/MohamedRef/glidesend/releases/assets/42");
        assert_eq!(file.source(2), file.url);
    }
}
