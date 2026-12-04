use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tokio::sync::mpsc;

use glidesend_core::{FileSource, QueuedFile};

#[derive(Default)]
struct AndroidQueueHub {
    sender: Option<mpsc::UnboundedSender<QueuedFile>>,
    early_buffer: Vec<QueuedFile>,
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    private_files_dir: Option<PathBuf>,
}

static ANDROID_QUEUE_HUB: OnceLock<Mutex<AndroidQueueHub>> = OnceLock::new();

fn hub() -> &'static Mutex<AndroidQueueHub> {
    ANDROID_QUEUE_HUB.get_or_init(|| Mutex::new(AndroidQueueHub::default()))
}

/// Returns the app's private configuration directory (never shared storage!) for storing
/// the TLS private key (`0600`) and persisted device alias.
pub fn resolve_private_config_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        if let Ok(guard) = hub().lock() {
            if let Some(dir) = &guard.private_files_dir {
                return dir.join("glidesend");
            }
        }
        if let Some(dir) = query_android_files_dir_via_jni() {
            return dir.join("glidesend");
        }
    }

    dirs::config_dir()
        .or_else(dirs::data_local_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("glidesend")
}

pub fn load_persisted_alias(config_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(config_dir.join("alias.txt")).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn save_persisted_alias(config_dir: &Path, alias: &str) {
    let trimmed = alias.trim();
    if !trimmed.is_empty() {
        let _ = std::fs::create_dir_all(config_dir);
        let _ = std::fs::write(config_dir.join("alias.txt"), trimmed.as_bytes());
    }
}

/// Notifies Android's `TransferForegroundService` to hold a wake-lock / foreground notification
/// strictly while a send or receive transfer is active.
pub fn set_transfer_service_active(active: bool) {
    #[cfg(target_os = "android")]
    {
        let method = if active {
            "startGlideSendTransferService"
        } else {
            "stopGlideSendTransferService"
        };
        call_activity_void_method(method);
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = active;
    }
}

pub fn init_platform_queue_channel() -> mpsc::UnboundedReceiver<QueuedFile> {
    let (tx, rx) = mpsc::unbounded_channel();
    if let Ok(mut guard) = hub().lock() {
        for queued in guard.early_buffer.drain(..) {
            let _ = tx.send(queued);
        }
        guard.sender = Some(tx);
    }
    rx
}

#[cfg(target_os = "android")]
fn enqueue_from_jni(file: QueuedFile) {
    if let Ok(mut guard) = hub().lock() {
        if let Some(tx) = &guard.sender {
            if tx.send(file.clone()).is_ok() {
                return;
            }
        }
        guard.early_buffer.push(file);
    }
}

pub async fn pick_media_or_files_zero_copy() -> Vec<QueuedFile> {
    #[cfg(target_os = "android")]
    {
        let _ = hub();
        call_activity_void_method("launchGlideSendMediaPicker");
        Vec::new()
    }

    #[cfg(not(target_os = "android"))]
    {
        let picked = rfd::AsyncFileDialog::new().pick_files().await.unwrap_or_default();
        let mut out = Vec::with_capacity(picked.len());
        for handle in picked {
            if let Ok(src) = FileSource::from_path(handle.path().to_path_buf()).await {
                out.push(QueuedFile::new(src));
            }
        }
        out
    }
}

#[cfg(target_os = "android")]
fn call_activity_void_method(method_name: &str) {
    let ctx = ndk_context::android_context();
    let Ok(vm) = (unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }) else {
        return;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return;
    };
    let activity = std::mem::ManuallyDrop::new(unsafe {
        jni::objects::JObject::from_raw(ctx.context().cast())
    });
    let _ = env.call_method(&*activity, method_name, "()V", &[]);
}

#[cfg(target_os = "android")]
fn query_android_files_dir_via_jni() -> Option<PathBuf> {
    let ctx = ndk_context::android_context();
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let context_obj = std::mem::ManuallyDrop::new(unsafe {
        jni::objects::JObject::from_raw(ctx.context().cast())
    });
    let files_dir_obj = env
        .call_method(&*context_obj, "getFilesDir", "()Ljava/io/File;", &[])
        .ok()?
        .l()
        .ok()?;
    let path_jstr: jni::objects::JString<'_> = env
        .call_method(files_dir_obj, "getAbsolutePath", "()Ljava/lang/String;", &[])
        .ok()?
        .l()
        .ok()?
        .into();
    let path_str: String = env.get_string(&path_jstr).ok()?.into();
    Some(PathBuf::from(path_str))
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ZeroCopyPickerBridge_nativeInitPrivateDir<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    files_dir: jni::objects::JString<'local>,
) {
    if let Ok(s) = env.get_string(&files_dir) {
        let dir = PathBuf::from(String::from(s));
        if let Ok(mut guard) = hub().lock() {
            guard.private_files_dir = Some(dir);
        }
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ZeroCopyPickerBridge_nativeOnMediaPicked<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    raw_fd: jni::sys::jint,
    display_name: jni::objects::JString<'local>,
    size_bytes: jni::sys::jlong,
    mime_type: jni::objects::JString<'local>,
) {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::sync::Arc;

    if raw_fd < 0 {
        return;
    }

    // SAFETY: `ZeroCopyPickerBridge.kt` calls `pfd.detachFd()` on a background thread.
    let owned_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };

    let name: String = env
        .get_string(&display_name)
        .map(Into::into)
        .unwrap_or_else(|_| "media.bin".to_string());
    let mime: String = env
        .get_string(&mime_type)
        .map(Into::into)
        .unwrap_or_else(|_| "application/octet-stream".to_string());
    let size = u64::try_from(size_bytes).unwrap_or(0);

    let source = FileSource::AndroidFd {
        fd: Arc::new(owned_fd),
        display_name: name,
        size,
        mime_type: mime,
    };
    enqueue_from_jni(QueuedFile::new(source));
}
