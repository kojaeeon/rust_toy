//! 일회성 실행. URL은 독립 프로세스가 처리하므로 호출자는 네트워크를 기다리지 않는다.
use crate::cli;
use std::ffi::{c_void, OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::time::Duration;
use windows_sys::Win32::Networking::WinHttp::*;

const CREATE_NO_WINDOW: u32 = 0x08000000;
pub const URL_TIMEOUT: Duration = Duration::from_secs(5);

pub fn launch_exe(path: &Path, args: &[OsString]) -> Result<(), String> {
    // Command::args로 넘겨 공백·따옴표·& 등의 인수를 셸 해석 없이 유지한다.
    Command::new(path)
        .args(args)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn().map(|_| ()).map_err(|e| format!("Cannot start {}: {e}", path.display()))
}

pub fn launch_url(url: &str) -> Result<(), String> {
    cli::web_url(url)?;
    let exe = std::env::current_exe().map_err(|e| format!("Cannot locate Hotkeys: {e}"))?;
    launch_exe(&exe, &["--url-worker".into(), url.into()])
}

/// 부모의 반환 값은 작업 시작 여부만 의미한다. HTTP 결과와 오류는 화면에 표시하지 않는다.
pub fn url_worker(url: &str) {
    // WinHTTP 단계별 timeout은 누적될 수 있다. 별도 watchdog으로 전체 수명을 5초로 제한한다.
    std::thread::spawn(|| {
        std::thread::sleep(URL_TIMEOUT);
        std::process::exit(0);
    });
    let _ = get(url);
}

struct Handle(*mut c_void);
impl Handle {
    fn new(value: *mut c_void) -> Result<Self, String> {
        if value.is_null() { Err(std::io::Error::last_os_error().to_string()) } else { Ok(Self(value)) }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // 각 핸들은 요청 → 연결 → 세션 순으로 해제된다.
        unsafe { WinHttpCloseHandle(self.0); }
    }
}
fn wide(value: &str) -> Vec<u16> { OsStr::new(value).encode_wide().chain(Some(0)).collect() }

fn get(url: &str) -> Result<(), String> {
    let target = cli::web_url(url)?;
    let agent = wide("Hotkeys/0.1.6");
    let host = wide(&target.host);
    let resource = wide(&target.resource);
    let verb = wide("GET");
    // UTF-16 버퍼는 API 호출 중 유효하며 WinHTTP의 기본 HTTPS 인증서 검증을 유지한다.
    unsafe {
        let session = Handle::new(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0))?;
        if WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 5000) == 0 { return Err("Cannot set HTTP timeouts".into()); }
        let connection = Handle::new(WinHttpConnect(session.0, host.as_ptr(), target.port, 0))?;
        let flags = if target.secure { WINHTTP_FLAG_SECURE } else { 0 };
        let request = Handle::new(WinHttpOpenRequest(connection.0, verb.as_ptr(), resource.as_ptr(), null(), null(), null(), flags))?;
        if WinHttpSendRequest(request.0, null(), 0, null_mut(), 0, 0, 0) == 0 { return Err("HTTP send failed".into()); }
        // 본문은 읽지 않는다. 헤더가 도착하거나 5초 제한에 도달하면 종료한다.
        WinHttpReceiveResponse(request.0, null_mut());
    }
    Ok(())
}
