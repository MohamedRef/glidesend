//! Running from an AppImage. Its WebKitGTK looks for the programs it starts (WebKitWebProcess and
//! the others) below the working folder instead of in the system's /usr/lib: scripts/linux-bundle.sh
//! puts them into the image and changes the path in the library. So the working folder is the
//! image's `usr` folder for as long as GlideSend runs.

use std::path::{Path, PathBuf};

/// Makes the image's `usr` folder the working folder when GlideSend runs from an AppImage, mounted
/// or unpacked. Called once, before the first web view and after every path of the command line
/// was read against the folder GlideSend was started in.
pub fn enter() {
    let Some(usr) = std::env::current_exe().ok().and_then(|exe| usr_folder(&exe)) else { return };
    if let Err(err) = std::env::set_current_dir(&usr) {
        tracing::error!("the AppImage's folder could not be entered: {err}");
    }
}

/// The AppImage file GlideSend runs from. `APPIMAGE` alone does not tell: a GlideSend started from
/// another app that is an AppImage (an editor's terminal) is handed that one's, and an update
/// would replace it.
pub fn image() -> Option<PathBuf> {
    usr_folder(&std::env::current_exe().ok()?)?;
    std::env::var_os("APPIMAGE").filter(|p| !p.is_empty()).map(PathBuf::from)
}

/// The `usr` folder of the image `exe` is in: `<image>/usr/bin/<exe>` beside `<image>/AppRun`. Known
/// by the files, not by `APPDIR`: a program that another AppImage starts gets that one's `APPDIR`,
/// and an unpacked image started by hand has none.
fn usr_folder(exe: &Path) -> Option<PathBuf> {
    let bin = exe.parent().filter(|dir| dir.ends_with("usr/bin"))?;
    let usr = bin.parent()?;
    usr.parent()?.join("AppRun").exists().then(|| usr.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::usr_folder;

    #[test]
    fn only_a_program_inside_an_image_enters_it() {
        let root = std::env::temp_dir().join(format!("glidesend-appdir-{}", uuid::Uuid::new_v4()));
        let bin = root.join("usr/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("glidesend-app");
        // An installed copy, /usr/bin/glidesend-app, or a portable folder.
        assert_eq!(usr_folder(&exe), None);
        std::fs::write(root.join("AppRun"), "").unwrap();
        assert_eq!(usr_folder(&exe), Some(root.join("usr")));
        assert_eq!(usr_folder(&root.join("bin/glidesend-app")), None);
        std::fs::remove_dir_all(root).unwrap();
    }
}
