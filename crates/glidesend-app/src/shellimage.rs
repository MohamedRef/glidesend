//! Windows' own picture of a file, as Explorer shows it: a frame of a video, or a photo in a
//! format GlideSend does not read (HEIC, once Windows has its extension for it), upright.

use std::ffi::c_void;
use std::path::Path;

use windows::core::HSTRING;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
};

/// The picture of the file at `path`, at most `size` pixels on its longer side. `None` where
/// Windows has none of its own for it (never the icon of its type).
pub fn picture(path: &Path, size: u32) -> Option<image::DynamicImage> {
    let path = path.to_path_buf();
    // A thread of its own: COM is set up the way Explorer's thumbnail makers expect.
    let made = std::thread::Builder::new()
        .name("shell-image".into())
        .spawn(move || {
            // SAFETY: matched by CoUninitialize below, after everything made in between is gone.
            let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let made = read(&path, size);
            if ready.is_ok() {
                // SAFETY: see above.
                unsafe { CoUninitialize() };
            }
            made
        })
        .ok()?
        .join()
        .ok()?;
    match made {
        Ok(picture) => {
            let larger = picture.width().max(picture.height()) > size;
            Some(if larger { picture.thumbnail(size, size) } else { picture })
        }
        Err(e) => {
            tracing::info!("no picture from Windows: {e}");
            None
        }
    }
}

fn read(path: &Path, size: u32) -> windows::core::Result<image::DynamicImage> {
    let side = i32::try_from(size).unwrap_or(i32::MAX);
    // SAFETY: the string outlives the call; the bitmap is this function's own and is deleted.
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        let bitmap =
            item.GetImage(SIZE { cx: side, cy: side }, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)?;
        let made = pixels(bitmap);
        let _ = DeleteObject(bitmap.into());
        made.ok_or_else(|| windows::core::Error::new(windows::Win32::Foundation::E_FAIL, "unreadable bitmap"))
    }
}

/// The bitmap's pixels. See-through ones are left on white, as a JPEG has none.
unsafe fn pixels(bitmap: HBITMAP) -> Option<image::DynamicImage> {
    let mut about = BITMAP::default();
    let bytes = i32::try_from(size_of::<BITMAP>()).ok()?;
    // SAFETY: `about` is a BITMAP of the size given.
    if unsafe { GetObjectW(bitmap.into(), bytes, Some((&raw mut about).cast::<c_void>())) } == 0 {
        return None;
    }
    let (width, height) = (u32::try_from(about.bmWidth).ok()?, about.bmHeight.unsigned_abs());
    if width == 0 || height == 0 {
        return None;
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: u32::try_from(size_of::<BITMAPINFOHEADER>()).ok()?,
            biWidth: about.bmWidth,
            // Below 0: the top row first.
            biHeight: -i32::try_from(height).ok()?,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: the buffer holds `height` rows of `width` 4-byte pixels, as `info` describes.
    let rows = unsafe {
        let screen = GetDC(None);
        let rows = GetDIBits(
            screen,
            bitmap,
            0,
            height,
            Some(bgra.as_mut_ptr().cast::<c_void>()),
            &raw mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        rows
    };
    if u32::try_from(rows).ok()? != height {
        return None;
    }
    // Colors come multiplied by the alpha. A bitmap without alpha has 0 there throughout.
    let alpha = bgra.chunks_exact(4).any(|p| p[3] != 0);
    let rgb = bgra
        .chunks_exact(4)
        .flat_map(|p| {
            let white = if alpha { 255 - p[3] } else { 0 };
            [p[2].saturating_add(white), p[1].saturating_add(white), p[0].saturating_add(white)]
        })
        .collect();
    image::RgbImage::from_raw(width, height, rgb).map(image::DynamicImage::ImageRgb8)
}

#[cfg(test)]
mod tests {
    /// Explorer's own picture of a file, in its colors and the right way up.
    #[test]
    fn windows_makes_the_picture() {
        let dir = std::env::temp_dir().join(format!("glidesend-shell-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("صورة.png");
        let mut two = image::RgbImage::from_pixel(600, 300, image::Rgb([250, 0, 0]));
        for (_, y, p) in two.enumerate_pixels_mut() {
            if y >= 150 {
                *p = image::Rgb([0, 0, 250]);
            }
        }
        two.save(&file).unwrap();
        let made = super::picture(&file, 200).expect("a picture").to_rgb8();
        assert_eq!((made.width(), made.height()), (200, 100));
        let (top, bottom) = (made.get_pixel(100, 20).0, made.get_pixel(100, 80).0);
        assert!(top[0] > 200 && top[2] < 50, "{top:?}");
        assert!(bottom[2] > 200 && bottom[0] < 50, "{bottom:?}");
        std::fs::write(dir.join("a.zzz"), "no picture").unwrap();
        assert!(super::picture(&dir.join("a.zzz"), 200).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
