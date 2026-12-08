//! Hotkeys 실행 파일의 진입점. 빌드 대상 OS에 따라 다른 `main`을 컴파일한다.

// Windows 일반 실행에서 콘솔 창 없이 트레이 앱으로 시작한다. 테스트 빌드에는 적용하지 않는다.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

// TOML 파서는 OS 독립적이다. Windows 실행과 모든 OS의 테스트에서 컴파일한다.
#[cfg(any(windows, test))]
mod config;
#[cfg(any(windows, test))]
mod clipboard;
#[cfg(any(windows, test))]
mod cli;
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
mod run_action;

#[cfg(windows)]
fn main() {
    let result = match cli::parse(std::env::args_os().skip(1), std::io::stdin().lock()) {
        Ok(cli::Invocation::Tray) => {
            if let Err(error) = windows_app::run() {
                windows_app::show_error(&error);
            }
            return;
        }
        Ok(cli::Invocation::Notify(notice)) => windows_app::show_notification(&notice.title, &notice.message),
        Ok(cli::Invocation::Exe { path, args }) => run_action::launch_exe(&path, &args),
        Ok(cli::Invocation::Url(url)) => run_action::launch_url(&url),
        Ok(cli::Invocation::UrlWorker(url)) => { run_action::url_worker(&url); return; }
        Err(error) => Err(error),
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
