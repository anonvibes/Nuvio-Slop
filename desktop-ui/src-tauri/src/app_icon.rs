//! The chosen App Icon, shown on the window and the taskbar.

fn icon_png(name: &str) -> Option<&'static [u8]> {
    macro_rules! icons {
        ($($name:literal),*) => {
            match name {
                $($name => Some(include_bytes!(concat!("../../public/app-icons/app_icon_", $name, ".png")).as_slice()),)*
                _ => None,
            }
        };
    }
    icons!("original", "gold", "rose_gold", "copper", "emerald", "arctic_blue", "graphite")
}

/// Windows keeps a small (title bar) and a big (taskbar) icon; Tauri's `set_icon` only sets the small one.
#[tauri::command]
pub fn set_app_icon(window: tauri::WebviewWindow, icon: String) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIcon, SendMessageW, ICON_BIG, ICON_SMALL, WM_SETICON,
    };
    let png = icon_png(&icon).ok_or("Unknown app icon")?;
    let image = tauri::image::Image::from_bytes(png).map_err(|error| error.to_string())?;
    let (width, height) = (image.width(), image.height());
    let mut pixels = image.rgba().to_vec();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    // All zero: the alpha channel alone decides what shows. Rows are padded to 16 bits.
    let mask = vec![0u8; (width.div_ceil(16) * 2 * height) as usize];
    let hwnd = window.hwnd().map_err(|error| error.to_string())?.0;
    // The handle lives as long as the window shows it; one per icon change.
    let handle = unsafe {
        CreateIcon(
            std::ptr::null_mut(),
            width as i32,
            height as i32,
            1,
            32,
            mask.as_ptr(),
            pixels.as_ptr(),
        )
    };
    if handle.is_null() {
        return Err("Windows could not create the icon".into());
    }
    for size in [ICON_SMALL, ICON_BIG] {
        unsafe { SendMessageW(hwnd, WM_SETICON, size as usize, handle as isize) };
    }
    Ok(())
}
