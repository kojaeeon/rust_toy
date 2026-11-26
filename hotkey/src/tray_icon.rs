//! 1번 시안: 키캡·번개. 내장 ICO와 사용자 지정 ICO의 수명을 관리한다.

const BUILTIN: &[u8] = include_bytes!("../assets/hotkeys.ico");

/// ICO 디렉터리에서 트레이 크기에 가장 가까운 프레임을 선택한다.
/// 축소가 확대보다 선명하므로 같은 차이면 큰 프레임을 우선한다.
fn frame(data: &[u8], size: u32) -> Option<&[u8]> {
    if data.get(..4)? != [0, 0, 1, 0] {
        return None;
    }
    let count = u16::from_le_bytes(data.get(4..6)?.try_into().ok()?) as usize;
    let mut best = None;
    for index in 0..count {
        let entry = data.get(6 + index * 16..6 + (index + 1) * 16)?;
        let width = if entry[0] == 0 {
            256
        } else {
            u32::from(entry[0])
        };
        let height = if entry[1] == 0 {
            256
        } else {
            u32::from(entry[1])
        };
        let length = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
        let bytes = data.get(offset..offset.checked_add(length)?)?;
        if width != height || bytes.is_empty() {
            continue;
        }
        let score = (width.abs_diff(size), width < size);
        if best.as_ref().is_none_or(|(previous, _)| score < *previous) {
            best = Some((score, bytes));
        }
    }
    best.map(|(_, bytes)| bytes)
}

#[cfg(windows)]
pub struct TrayIcon(windows_sys::Win32::UI::WindowsAndMessaging::HICON);

#[cfg(windows)]
impl TrayIcon {
    pub fn load(custom: Option<&std::path::Path>) -> Result<Self, String> {
        let (icon, warning) = Self::load_with_warning(custom)?;
        if let Some(message) = warning {
            use std::ptr::null_mut;
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let message: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
            let title: Vec<u16> = "Hotkeys".encode_utf16().chain(Some(0)).collect();
            unsafe { MessageBoxW(null_mut(), message.as_ptr(), title.as_ptr(), MB_ICONWARNING) };
        }
        Ok(icon)
    }

    /// 재설정 중에는 중첩 메시지 루프를 열지 않고 경고를 호출자에게 반환한다.
    pub fn load_with_warning(custom: Option<&std::path::Path>) -> Result<(Self, Option<String>), String> {
        use std::os::windows::ffi::OsStrExt;
        use std::ptr::null_mut;
        use windows_sys::Win32::UI::WindowsAndMessaging::*;

        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
        let mut warning = None;
        if let Some(path) = custom {
            let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            // LR_SHARED를 쓰지 않는다. 성공한 핸들은 Drop에서 직접 해제한다.
            let handle = unsafe {
                LoadImageW(
                    null_mut(),
                    name.as_ptr(),
                    IMAGE_ICON,
                    size,
                    size,
                    LR_LOADFROMFILE,
                )
            };
            if !handle.is_null() {
                return Ok((Self(handle as HICON), None));
            }
            let error = std::io::Error::last_os_error();
            warning = Some(format!(
                "Cannot load tray icon {}: {error}\nUsing the built-in keycap icon.",
                path.display()
            ));
        }
        let bytes = frame(BUILTIN, size as u32).ok_or("Invalid built-in tray icon")?;
        // Win32의 인수는 *mut지만 리소스 바이트를 변경하지 않는 API다.
        let handle = unsafe {
            CreateIconFromResourceEx(
                bytes.as_ptr() as *mut u8,
                bytes.len() as u32,
                1,
                0x0003_0000,
                size,
                size,
                0,
            )
        };
        if handle.is_null() {
            return Err(format!(
                "Cannot load built-in tray icon: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok((Self(handle), warning))
    }

    pub fn handle(&self) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
        self.0
    }
}

#[cfg(windows)]
impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_has_frames_for_small_tray_and_high_dpi_sizes() {
        for size in [16, 20, 24, 32, 40, 48, 64, 256] {
            assert!(!frame(BUILTIN, size).unwrap().is_empty());
        }
        assert!(frame(&[], 16).is_none());
        assert!(frame(&BUILTIN[..10], 16).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn native_loader_accepts_builtin_and_custom_icons() {
        let builtin = TrayIcon::load(None).unwrap();
        assert!(!builtin.handle().is_null());
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/hotkeys.ico");
        let custom = TrayIcon::load(Some(&path)).unwrap();
        assert!(!custom.handle().is_null());
    }
}
