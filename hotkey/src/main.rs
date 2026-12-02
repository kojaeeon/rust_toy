//! Hotkeys 실행 파일의 진입점. 빌드 대상 OS에 따라 다른 `main`을 컴파일한다.

// Windows 일반 실행에서 콘솔 창 없이 트레이 앱으로 시작한다. 테스트 빌드에는 적용하지 않는다.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

// TOML 파서는 OS 독립적이다. Windows 실행과 모든 OS의 테스트에서 컴파일한다.
#[cfg(any(windows, test))]
mod config;
#[cfg(any(windows, test))]
mod notification;
#[cfg(any(windows, test))]
mod registrations;
#[cfg(any(windows, test))]
mod tray_icon;
// Win32 FFI를 사용하는 모듈은 Windows 대상으로 빌드할 때만 포함한다.
#[cfg(windows)]
mod windows_app;

#[cfg(windows)]
fn main() {
    let mut args = std::env::args_os().skip(1);
    let result = match args.next().as_deref() {
        None => {
            if let Err(error) = windows_app::run() {
                windows_app::show_error(&error);
            }
            return;
        }
        Some(command) if command == "notify" => {
            notification::parse(args, std::io::stdin().lock())
                .and_then(|notice| windows_app::show_notification(&notice.title, &notice.message))
        }
        Some(_) => Err(notification::USAGE.to_owned()),
    };
    if let Err(error) = result {
        windows_app::show_error(&error);
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Hotkeys runs on Windows.");
}
