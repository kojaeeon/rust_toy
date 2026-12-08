//! 값을 로컬 Windows 클립보드에 복사한다. 키 입력은 보내지 않는다.

fn clipboard_units(text: &str) -> Vec<u16> {
    let mut units = Vec::new();
    let mut previous = None;
    for unit in text.encode_utf16() {
        // CF_UNICODETEXT의 줄바꿈은 CRLF다. 이미 있는 CRLF는 보존한다.
        if unit == 10 && previous != Some(13) {
            units.push(13);
        }
        units.push(unit);
        previous = Some(unit);
    }
    units.push(0);
    units
}

#[cfg(windows)]
pub fn copy(owner: windows_sys::Win32::Foundation::HWND, text: &str) -> std::io::Result<()> {
    use std::{io, mem::size_of_val, ptr::copy_nonoverlapping};
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };

    // WinUser.h의 표준 CF_UNICODETEXT(13). OLE 초기화는 필요하지 않다.
    const CF_UNICODETEXT: u32 = 13;

    if owner.is_null() || text.is_empty() || text.contains('\0') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let units = clipboard_units(text);
    unsafe {
        // 기존 클립보드를 지우기 전에 메모리 준비를 끝낸다.
        let mem = GlobalAlloc(GMEM_MOVEABLE, size_of_val(units.as_slice()));
        if mem.is_null() {
            return Err(io::Error::last_os_error());
        }
        let buffer = GlobalLock(mem).cast::<u16>();
        if buffer.is_null() {
            let error = io::Error::last_os_error();
            GlobalFree(mem);
            return Err(error);
        }
        copy_nonoverlapping(units.as_ptr(), buffer, units.len());
        GlobalUnlock(mem);

        if OpenClipboard(owner) == 0 {
            let error = io::Error::last_os_error();
            GlobalFree(mem);
            return Err(error);
        }
        let result = if EmptyClipboard() == 0 || SetClipboardData(CF_UNICODETEXT, mem).is_null() {
            let error = io::Error::last_os_error();
            GlobalFree(mem);
            Err(error)
        } else {
            // 성공하면 Windows가 메모리 소유권을 넘겨받는다.
            Ok(())
        };
        CloseClipboard();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_unicode_and_windows_line_endings_with_one_terminator() {
        let expected: Vec<u16> = "한글😀\r\nA\r\nB\0".encode_utf16().collect();
        assert_eq!(clipboard_units("한글😀\nA\r\nB"), expected);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "writes to the system clipboard; run in a dedicated desktop session"]
    fn win32_clipboard_round_trip() {
        use std::ptr::null_mut;
        use windows_sys::Win32::System::{
            DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_POPUP,
        };

        unsafe {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let window = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            assert!(!window.is_null());
            for text in ["이전 값", "한글 😀\nSELECT 1"] {
                copy(window, text).unwrap();
                assert_ne!(OpenClipboard(window), 0);
                let mem = GetClipboardData(13);
                assert!(!mem.is_null());
                let ptr = GlobalLock(mem).cast::<u16>();
                assert!(!ptr.is_null());
                let expected = clipboard_units(text);
                assert!(GlobalSize(mem) >= std::mem::size_of_val(expected.as_slice()));
                let actual = std::slice::from_raw_parts(ptr, expected.len()).to_vec();
                GlobalUnlock(mem);
                CloseClipboard();
                assert_eq!(actual, expected);
            }
            DestroyWindow(window);
        }
    }
}
