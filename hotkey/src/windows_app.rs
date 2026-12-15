//! 숨은 Win32 창, 트레이 아이콘, 전역 단축키와 입력 전송을 관리한다.

use crate::config::{self, Action, Binding, Group, GroupStep, ALT, CTRL, SHIFT, WIN};
use crate::registrations::Registrations;
use crate::tray_icon::TrayIcon;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// 트레이 콜백은 앱 전용 메시지를 받는다. 타이머 ID와 메뉴 항목 ID는 각 API 안에서 구분된다.
const TRAY_MESSAGE: u32 = WM_APP + 1;
const SEND_TIMER: usize = 1;
const EDIT: usize = 1;
const EXIT: usize = 2;
const RELOAD: usize = 3;
const TOGGLE_PAUSE: usize = 4;
const FIRST_GROUP: usize = 5;
const MODIFIERS: [(u32, u16); 4] = [
    (CTRL, VK_CONTROL),
    (ALT, VK_MENU),
    (SHIFT, VK_SHIFT),
    (WIN, VK_LWIN),
];

// 키를 뗄 때까지 기다리는 한 건의 입력. 처음 활성화되어 있던 창과 시작 시각을 기억한다.
struct Pending {
    index: usize,
    target: HWND,
    started: Instant,
}

// 창 프로시저가 참조하는 상태. run_window가 실행되는 동안 호출자의 스택에 살아 있다.
struct State {
    bindings: Vec<Binding>,
    icon: TrayIcon,
    hotkeys: Registrations,
    paused: bool,
    config_path: PathBuf,
    pending: Option<Pending>,
    taskbar_created: u32,
    running_groups: HashMap<String, JoinHandle<()>>,
}

// W 접미사 Win32 API에 전달할 UTF-16 문자열. 끝의 0은 C 문자열의 종료 표시다.
fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

fn last_error(operation: &str) -> String {
    format!("{operation}: {}", io::Error::last_os_error())
}

// 메시지 박스 호출이 끝날 때까지 임시 Vec이 살아 있어 전달한 포인터를 읽을 수 있다.
pub fn show_error(text: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            wide("Hotkeys").as_ptr(),
            MB_ICONERROR,
        );
    }
}

/// 트레이를 시작하지 않고 호출한 프로세스에서 확인 팝업을 표시한다.
pub fn show_notification(title: &str, message: &str) -> Result<(), String> {
    let title = wide(title);
    let message = wide(message);
    let button = unsafe {
        MessageBoxW(
            null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND,
        )
    };
    if button == 0 {
        return Err(last_error("MessageBoxW"));
    }
    Ok(())
}

/// 실행 파일 옆에서 설정을 읽은 뒤 Win32 창과 메시지 루프를 시작한다.
pub fn run() -> Result<(), String> {
    let mut config_path = std::env::current_exe().map_err(|error| error.to_string())?;
    config_path.set_file_name("hotkeys.toml");
    let source = fs::read_to_string(&config_path)
        .map_err(|error| format!("Cannot read {}: {error}", config_path.display()))?;
    let settings = config::parse(&source)?;
    let icon_path = settings.tray.icon_path(&config_path);
    let icon = TrayIcon::load(icon_path.as_deref())?;
    let mut state = State {
        bindings: settings.bindings,
        icon,
        hotkeys: Registrations::default(),
        paused: false,
        config_path,
        pending: None,
        taskbar_created: 0,
        running_groups: HashMap::new(),
    };
    unsafe { run_window(&mut state) }
}

// Win32가 요구하는 콜백 시그니처와 구조체 초기화 규약을 따른다.
// GWLP_USERDATA의 포인터는 state가 살아 있는 동안만 연결하며 창을 파괴하기 전에 지운다.
unsafe fn run_window(state: &mut State) -> Result<(), String> {
    let instance = GetModuleHandleW(null());
    let class_name = wide("MoveHotkeysWindow");
    let mut class: WNDCLASSW = zeroed();
    class.hInstance = instance;
    class.lpszClassName = class_name.as_ptr();
    class.lpfnWndProc = Some(window_proc);
    if RegisterClassW(&class) == 0 {
        return Err(last_error("Cannot register the tray window"));
    }
    // 숨은 최상위 창도 Explorer가 보내는 TaskbarCreated 브로드캐스트를 받을 수 있다.
    let window = CreateWindowExW(
        0,
        class_name.as_ptr(),
        wide("Hotkeys").as_ptr(),
        WS_OVERLAPPED,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if window.is_null() {
        return Err(last_error("Cannot create the tray window"));
    }

    let result = (|| {
        register_bindings(window, &mut state.hotkeys, &state.bindings)?;
        state.taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        // Win32 콜백에 Rust 상태를 넘기는 연결점. 수명 관리는 Rust 쪽에서 책임진다.
        SetWindowLongPtrW(window, GWLP_USERDATA, state as *mut State as isize);
        if !tray_icon(window, NIM_ADD, &state.icon, state.paused) {
            return Err("Cannot add the notification area icon.".into());
        }
        let mut message: MSG = zeroed();
        loop {
            // GetMessageW: 양수는 처리할 메시지, 0은 WM_QUIT, -1은 오류다.
            let status = GetMessageW(&mut message, null_mut(), 0, 0);
            if status == 0 {
                return Ok(());
            }
            if status == -1 {
                return Err(last_error("Cannot read Windows messages"));
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    })();

    // 정상 종료, 등록 중 실패, 메시지 루프 실패가 이 정리 경로를 공유한다.
    state.hotkeys.clear(|id| { UnregisterHotKey(window, id); });
    SetWindowLongPtrW(window, GWLP_USERDATA, 0);
    tray_icon(window, NIM_DELETE, &state.icon, state.paused);
    DestroyWindow(window);
    result
}

unsafe fn tray_icon(window: HWND, operation: u32, icon: &TrayIcon, paused: bool) -> bool {
    // 셸은 cbSize로 구조체 크기를 확인하고 창 핸들과 아이콘 ID의 쌍으로 아이콘을 식별한다.
    let mut data: NOTIFYICONDATAW = zeroed();
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = TRAY_MESSAGE;
    data.hIcon = icon.handle();
    let tip = wide(if paused { "Hotkeys — Paused" } else { "Hotkeys — Active" });
    data.szTip[..tip.len()].copy_from_slice(&tip);
    Shell_NotifyIconW(operation, &data) != 0
}

// extern "system"은 운영체제 콜백 호출 규약을 선택한다.
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // EmptyClipboard는 이전 소유자에게 이 메시지를 동기적으로 보낼 수 있다.
    // 즉시 데이터를 제공하므로 처리할 상태가 없다.
    if message == WM_DESTROYCLIPBOARD {
        return 0;
    }
    let state_ptr = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut State;
    // 창 생성·종료 중에는 상태 포인터가 비어 있을 수 있다. 기본 창 프로시저에 위임한다.
    let Some(state) = state_ptr.as_mut() else {
        return DefWindowProcW(window, message, wparam, lparam);
    };
    match message {
        WM_HOTKEY => {
            // 등록 ID는 1부터, Vec 인덱스는 0부터다. 잘못된 ID는 범위 검사로 걸러낸다.
            if state.paused { return 0; }
            if let Some(index) = state.hotkeys.index(wparam) {
                if let Action::Clipboard(text) = &state.bindings[index].action {
                    if crate::clipboard::copy(window, text).is_err() {
                        MessageBeep(MB_ICONWARNING);
                    }
                    return 0;
                }
                if let Action::Launch(exe) = &state.bindings[index].action {
                    if let Err(error) = launch_command(exe, &state.config_path)
                        .and_then(|mut command| command.spawn())
                    {
                        show_error(&format!("Cannot start {}: {error}", exe.display()));
                    }
                    return 0;
                }
                if let Action::Group(group) = &state.bindings[index].action {
                    start_group(group, &state.config_path, &mut state.running_groups);
                    return 0;
                }
                let target = GetForegroundWindow();
                // 콜백을 막지 않고 20ms 타이머로 키 해제를 확인한다. 새 입력은 대기 슬롯을 덮어쓴다.
                if !target.is_null() && SetTimer(window, SEND_TIMER, 20, None) != 0 {
                    state.pending = Some(Pending {
                        index,
                        target,
                        started: Instant::now(),
                    });
                }
            }
        }
        WM_TIMER if wparam == SEND_TIMER => {
            if let Some(pending) = state.pending.as_ref() {
                let binding = &state.bindings[pending.index];
                // 다른 창으로 전환됐거나 3초가 지나면 예약을 버린다.
                if GetForegroundWindow() != pending.target
                    || pending.started.elapsed() > Duration::from_secs(3)
                {
                    state.pending = None;
                    KillTimer(window, SEND_TIMER);
                } else if keys_released(binding.chord.key) {
                    // 물리 키가 모두 해제된 뒤 전송해야 사용자의 보조키 상태와 섞이지 않는다.
                    let target = pending.target;
                    state.pending = None;
                    KillTimer(window, SEND_TIMER);
                    if !send_action(&binding.action, target) {
                        MessageBeep(MB_ICONWARNING);
                    }
                }
            }
        }
        TRAY_MESSAGE if lparam as u32 == WM_RBUTTONUP || lparam as u32 == WM_CONTEXTMENU => {
            // TrackPopupMenu가 중첩 메시지를 처리하는 동안 State를 빌리지 않는다.
            let paused = state.paused;
            let names: Vec<_> = state
                .bindings
                .iter()
                .filter_map(|binding| match &binding.action {
                    Action::Group(group) => Some(group.name.clone()),
                    _ => None,
                })
                .collect();
            if let Some(name) = show_tray_menu(window, paused, &names) {
                // 중첩 루프에서 설정을 다시 읽었을 수 있어 현재 묶음을 이름으로 찾는다.
                let state = &mut *state_ptr;
                let group = state.bindings.iter().find_map(|binding| match &binding.action {
                    Action::Group(group) if group.name == name => Some(group),
                    _ => None,
                });
                if let Some(group) = group {
                    start_group(group, &state.config_path, &mut state.running_groups);
                }
            }
        }
        WM_COMMAND => {
            match wparam & 0xffff {
                EDIT => {
                    let path = state.config_path.clone();
                    open_settings(window, path);
                }
                RELOAD => {
                    // 오류/경고 대화상자는 State의 변경 작업을 마친 뒤 표시한다.
                    let result = reload_settings(window, state);
                    match result {
                        Ok(Some(warning)) => show_error(&warning),
                        Err(error) => show_error(&error),
                        _ => {}
                    }
                }
                TOGGLE_PAUSE => {
                    let result = toggle_pause(window, state);
                    if let Err(error) = result { show_error(&error); }
                }
                EXIT => PostQuitMessage(0),
                _ => {}
            }
        }
        WM_CLOSE => PostQuitMessage(0),
        // Explorer가 다시 시작되면 트레이 아이콘만 다시 추가한다.
        other if other != 0 && other == state.taskbar_created => {
            tray_icon(window, NIM_ADD, &state.icon, state.paused);
        }
        _ => return DefWindowProcW(window, message, wparam, lparam),
    }
    0
}

fn resolve_from_config(path: &Path, config_path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        config_path.with_file_name(path)
    }
}

fn launch_command(exe: &Path, config_path: &Path) -> io::Result<Command> {
    let exe = resolve_from_config(exe, config_path);
    let folder = exe.parent().filter(|_| exe.is_absolute()).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "The executable path must resolve to an absolute path",
        )
    })?;
    let mut command = Command::new(&exe);
    command.current_dir(folder);
    Ok(command)
}

fn group_command(step: &GroupStep, config_path: &Path) -> io::Result<Command> {
    let mut command = if step.program.parent() == Some(Path::new("")) {
        let mut command = Command::new(&step.program);
        command.current_dir(config_path.with_file_name("."));
        command
    } else {
        launch_command(&step.program, config_path)?
    };
    if let Some(cwd) = &step.cwd {
        let cwd = resolve_from_config(cwd, config_path);
        if !cwd.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cwd must resolve to an absolute path",
            ));
        }
        command.current_dir(cwd);
    }
    command.args(&step.args);
    Ok(command)
}

fn run_group(group: &Group, config_path: &Path) -> Result<(), String> {
    for (index, step) in group.steps.iter().enumerate() {
        let result = (|| {
            let mut command = group_command(step, config_path)?;
            if step.wait {
                let status = command.status()?;
                if !status.success() {
                    return Err(io::Error::other(format!("Process ended with {status}")));
                }
            } else {
                command.spawn()?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            return Err(format!(
                "{} · Step {} ({}): {error}",
                group.name,
                index + 1,
                step.name
            ));
        }
    }
    Ok(())
}

fn start_group(group: &Group, config_path: &Path, running: &mut HashMap<String, JoinHandle<()>>) {
    running.retain(|_, worker| !worker.is_finished());
    if running.contains_key(&group.name) {
        return;
    }
    let name = group.name.clone();
    let group = group.clone();
    let config_path = config_path.to_path_buf();
    match thread::Builder::new().spawn(move || {
        if let Err(error) = run_group(&group, &config_path) {
            show_error(&error);
        }
    }) {
        Ok(worker) => {
            running.insert(name, worker);
        }
        Err(error) => show_error(&format!("Cannot start {name}: {error}")),
    }
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    #[test]
    fn relative_exe_uses_the_config_directory_and_its_own_working_directory() {
        let command = launch_command(
            Path::new(r"apps\포터블 앱\app.exe"),
            Path::new(r"C:\Hotkeys\hotkeys.toml"),
        )
        .unwrap();
        assert_eq!(
            command.get_program(),
            OsStr::new(r"C:\Hotkeys\apps\포터블 앱\app.exe")
        );
        assert_eq!(
            command.get_current_dir(),
            Some(Path::new(r"C:\Hotkeys\apps\포터블 앱"))
        );
        assert_eq!(command.get_args().count(), 0);
    }

    #[test]
    fn group_step_args_and_cwd_use_the_config_directory() {
        let step = GroupStep {
            name: "Open logs".into(),
            program: PathBuf::from(r"tools\logwatch.exe"),
            args: vec![r"logs\server log.txt".into()],
            cwd: Some(PathBuf::from("server")),
            wait: false,
        };
        let command = group_command(&step, Path::new(r"C:\Hotkeys\hotkeys.toml")).unwrap();
        assert_eq!(command.get_program(), OsStr::new(r"C:\Hotkeys\tools\logwatch.exe"));
        assert_eq!(command.get_current_dir(), Some(Path::new(r"C:\Hotkeys\server")));
        assert_eq!(command.get_args().collect::<Vec<_>>(), [OsStr::new(r"logs\server log.txt")]);
    }

    #[test]
    fn waited_exit_controls_whether_the_next_step_is_started() {
        let folder = std::env::temp_dir();
        let mut group = Group {
            name: "Deployment".into(),
            steps: vec![
                GroupStep {
                    name: "Build".into(),
                    program: "cmd.exe".into(),
                    args: ["/D", "/C", "exit", "23"].map(str::to_owned).to_vec(),
                    cwd: None,
                    wait: true,
                },
                GroupStep {
                    name: "Deploy".into(),
                    program: folder.join("hotkeys-test-missing").join("deploy.exe"),
                    args: vec![],
                    cwd: None,
                    wait: false,
                },
            ],
        };
        let config = folder.join("hotkeys.toml");
        let error = run_group(&group, &config).unwrap_err();
        assert!(error.contains("Step 1 (Build)") && error.contains("23"), "{error}");
        group.steps[0].args[3] = "0".into();
        let error = run_group(&group, &config).unwrap_err();
        assert!(error.contains("Step 2 (Deploy)"), "{error}");
    }

    #[test]
    fn windows_child_starts_in_the_exe_directory() {
        let root = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let exe = root.join(r"System32\cmd.exe");
        let mut command = launch_command(&exe, Path::new(r"C:\Unused\hotkeys.toml")).unwrap();
        let output = command.args(["/D", "/C", "cd"]).output().unwrap();
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout)
            .trim()
            .eq_ignore_ascii_case(&exe.parent().unwrap().to_string_lossy()));
    }
}

unsafe fn show_tray_menu(window: HWND, paused: bool, names: &[String]) -> Option<&str> {
    let menu = CreatePopupMenu();
    if menu.is_null() { return None; }
    AppendMenuW(menu, MF_STRING, EDIT, wide("Open settings").as_ptr());
    AppendMenuW(menu, MF_STRING, RELOAD, wide("Reload settings").as_ptr());
    AppendMenuW(menu, MF_STRING, TOGGLE_PAUSE,
        wide(if paused { "Resume hotkeys" } else { "Pause hotkeys" }).as_ptr());
    if !names.is_empty() {
        let groups = CreatePopupMenu();
        if !groups.is_null() {
            for (index, name) in names.iter().enumerate() {
                let label = name.replace('&', "&&");
                AppendMenuW(groups, MF_STRING, FIRST_GROUP + index, wide(label).as_ptr());
            }
            if AppendMenuW(menu, MF_POPUP, groups as usize, wide("Run group").as_ptr()) == 0 {
                DestroyMenu(groups);
            }
        }
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, EXIT, wide("Exit").as_ptr());
    let mut selected = 0;
    let mut point: POINT = zeroed();
    if GetCursorPos(&mut point) != 0 {
        SetForegroundWindow(window);
        selected = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x, point.y, 0, window, null());
        // 메뉴를 닫은 뒤 별도 메시지에서 상태를 변경한다.
        PostMessageW(window, WM_NULL, 0, 0);
        if (1..FIRST_GROUP).contains(&(selected as usize)) {
            PostMessageW(window, WM_COMMAND, selected as usize, 0);
        }
    }
    DestroyMenu(menu);
    (selected as usize)
        .checked_sub(FIRST_GROUP)
        .and_then(|index| names.get(index))
        .map(String::as_str)
}

unsafe fn open_settings(window: HWND, config_path: PathBuf) {
    let result = ShellExecuteW(window, wide("open").as_ptr(),
        wide(config_path).as_ptr(), null(), null(), SW_SHOWNORMAL);
    if result as isize <= 32 {
        show_error("Open hotkeys.toml in a text editor, save, then choose Reload settings.");
    }
}

unsafe fn register_bindings(window: HWND, keys: &mut Registrations, bindings: &[Binding]) -> Result<(), String> {
    let chords: Vec<_> = bindings.iter().map(|binding| binding.chord).collect();
    keys.replace(&chords, |id, chord| {
        if RegisterHotKey(window, id, chord.modifiers | MOD_NOREPEAT, u32::from(chord.key)) == 0 {
            let name = &bindings.iter().find(|binding| binding.chord == chord).unwrap().name;
            Err(last_error(&format!("Cannot register {name}; previous settings were kept")))
        } else { Ok(()) }
    }, |id| { UnregisterHotKey(window, id); })
}

unsafe fn cancel_pending(window: HWND, state: &mut State) {
    state.pending = None;
    KillTimer(window, SEND_TIMER);
    let mut message: MSG = zeroed();
    while PeekMessageW(&mut message, window, WM_HOTKEY, WM_HOTKEY, PM_REMOVE) != 0 {}
}

unsafe fn reload_settings(window: HWND, state: &mut State) -> Result<Option<String>, String> {
    let source = fs::read_to_string(&state.config_path)
        .map_err(|error| format!("Cannot read {}: {error}", state.config_path.display()))?;
    let settings = config::parse(&source)?;
    let path = settings.tray.icon_path(&state.config_path);
    let (icon, mut warning) = TrayIcon::load_with_warning(path.as_deref())?;
    if !state.paused {
        register_bindings(window, &mut state.hotkeys, &settings.bindings)?;
    }
    cancel_pending(window, state);
    state.bindings = settings.bindings;
    if tray_icon(window, NIM_MODIFY, &icon, state.paused) {
        state.icon = icon;
    } else {
        warning = Some("Settings reloaded, but the tray icon could not be refreshed.".into());
    }
    Ok(warning)
}

unsafe fn toggle_pause(window: HWND, state: &mut State) -> Result<(), String> {
    if state.paused {
        register_bindings(window, &mut state.hotkeys, &state.bindings)?;
        state.paused = false;
    } else {
        state.hotkeys.clear(|id| { UnregisterHotKey(window, id); });
        state.paused = true;
    }
    cancel_pending(window, state);
    tray_icon(window, NIM_MODIFY, &state.icon, state.paused);
    Ok(())
}

// GetAsyncKeyState 반환값의 최상위 비트가 설정되면 현재 눌린 키다.
// 부호 있는 반환값이 음수인지 확인해 이 비트를 판별한다.
unsafe fn keys_released(key: u16) -> bool {
    [key, VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
        .into_iter()
        .all(|key| GetAsyncKeyState(i32::from(key)) >= 0)
}

// INPUT의 태그를 키보드로 지정하고 유니언의 ki 필드에 키 이벤트를 채운다.
fn input(key: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

unsafe fn send_action(action: &Action, target: HWND) -> bool {
    // 입력 배열을 먼저 모두 구성한 뒤 순서대로 SendInput에 한 번 전달한다.
    let mut events = Vec::new();
    match action {
        Action::Text(text) => {
            // 키보드 배열을 거치지 않고 UTF-16 코드 유닛을 보낸다. 이모지는 두 유닛이 될 수 있다.
            for unit in text.encode_utf16() {
                events.push(input(0, unit, KEYEVENTF_UNICODE));
                events.push(input(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
            }
        }
        Action::TypeKeys(text) => {
            // 포커스 창의 입력 스레드에서 사용 중인 자판을 기준으로 매핑한다.
            let thread_id = GetWindowThreadProcessId(target, null_mut());
            if thread_id == 0 {
                return false;
            }
            let layout = GetKeyboardLayout(thread_id);
            if layout.is_null() {
                return false;
            }
            let caps_lock = GetKeyState(i32::from(VK_CAPITAL)) & 1 != 0;
            let Some(typed) = type_key_events(text, caps_lock, |byte| {
                let value = VkKeyScanExW(u16::from(byte), layout);
                if value == -1 {
                    return None;
                }
                let value = value as u16;
                let modifiers = value >> 8;
                // Shift만 허용한다. Ctrl/Alt 조합은 문자 대신 앱 명령을 실행할 수 있다.
                if modifiers > 1 {
                    return None;
                }
                let scan = MapVirtualKeyExW(u32::from(value & 0xff), MAPVK_VK_TO_VSC, layout);
                if !(1..=0x7f).contains(&scan) {
                    return None;
                }
                Some((scan as u16, modifiers == 1))
            }) else {
                return false;
            };
            events = typed;
        }
        Action::Send(chord) => {
            // 보조키 누름 → 주키 누름/해제 → 보조키 역순 해제. 반복자를 복제해 양방향으로 순회한다.
            let active = MODIFIERS
                .into_iter()
                .filter(|(bit, _)| chord.modifiers & bit != 0);
            for (_, key) in active.clone() {
                events.push(input(key, 0, key_flags(key)));
            }
            let flags = key_flags(chord.key);
            events.push(input(chord.key, 0, flags));
            events.push(input(chord.key, 0, flags | KEYEVENTF_KEYUP));
            for (_, key) in active.rev() {
                events.push(input(key, 0, key_flags(key) | KEYEVENTF_KEYUP));
            }
        }
        Action::Clipboard(_) | Action::Launch(_) | Action::Group(_) => return false,
    }
    // 이벤트를 구성하는 동안 포커스가 바뀌었으면 더 이상 입력하지 않는다.
    if GetForegroundWindow() != target {
        return false;
    }
    // 반환값은 실제로 큐에 추가된 이벤트 수다. 일부만 추가되어도 실패로 판단한다.
    SendInput(
        events.len() as u32,
        events.as_ptr(),
        size_of::<INPUT>() as i32,
    ) == events.len() as u32
}

fn type_key_events(
    text: &str,
    caps_lock: bool,
    mut lookup: impl FnMut(u8) -> Option<(u16, bool)>,
) -> Option<Vec<INPUT>> {
    const LEFT_SHIFT_SCAN: u16 = 0x2a;
    let mut events = Vec::with_capacity(text.len() * 4);
    for byte in text.bytes() {
        let (scan, upper_shift) = lookup(byte)?;
        let shift = upper_shift ^ (caps_lock && byte.is_ascii_alphabetic());
        if shift {
            events.push(input(0, LEFT_SHIFT_SCAN, KEYEVENTF_SCANCODE));
        }
        events.push(input(0, scan, KEYEVENTF_SCANCODE));
        events.push(input(0, scan, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP));
        if shift {
            events.push(input(0, LEFT_SHIFT_SCAN, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP));
        }
    }
    Some(events)
}

#[cfg(test)]
mod type_keys_tests {
    use super::*;

    #[test]
    fn queues_scancodes_in_order_with_shift_and_balanced_keyup() {
        let lookup = |byte| match byte {
            b'a' => Some((0x1e, false)),
            b'<' => Some((0x33, true)),
            _ => None,
        };
        let read = |events: Vec<INPUT>| {
            events.into_iter().map(|event| {
                let key = unsafe { event.Anonymous.ki };
                assert_eq!(key.wVk, 0);
                assert_eq!(key.dwFlags & !KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE);
                (key.wScan, key.dwFlags & KEYEVENTF_KEYUP != 0)
            }).collect::<Vec<_>>()
        };
        assert_eq!(read(type_key_events("a<", false, lookup).unwrap()),
            [(0x1e, false), (0x1e, true), (0x2a, false), (0x33, false), (0x33, true), (0x2a, true)]);
        assert_eq!(read(type_key_events("a", true, lookup).unwrap()),
            [(0x2a, false), (0x1e, false), (0x1e, true), (0x2a, true)]);
        assert!(type_key_events("a?", false, lookup).is_none());
    }
}

// 방향키 등 Win32가 확장 키로 분류하는 가상 키에는 별도 플래그를 붙인다.
fn key_flags(key: u16) -> u32 {
    match key {
        VK_PRIOR | VK_NEXT | VK_END | VK_HOME | VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN
        | VK_INSERT | VK_DELETE | VK_LWIN => KEYEVENTF_EXTENDEDKEY,
        _ => 0,
    }
}
