//! TOML 문자열을 읽어 실행 가능한 단축키 규칙으로 변환하고 충돌을 검사한다.

use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

// Win32의 MOD_* 값과 일치하는 비트. 조합은 비트 OR(`|`)로 저장한다.
pub const ALT: u32 = 1;
pub const CTRL: u32 = 2;
pub const SHIFT: u32 = 4;
pub const WIN: u32 = 8;

/// 보조키 비트마스크와 가상 키 코드의 쌍. `Eq`와 `Hash`는 중복 검사에 사용한다.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Chord {
    pub modifiers: u32,
    pub key: u16,
}

#[derive(Debug)]
// 각 variant에 해당 동작이 필요로 하는 값만 보관한다.
pub enum Action {
    Text(String),
    TypeKeys(String),
    Clipboard(String),
    Send(Chord),
    Launch(PathBuf),
    Group(Group),
}

#[derive(Debug)]
// 원래의 trigger 표기도 보존해 등록 실패 시 사용자 입력을 그대로 보여 준다.
pub struct Binding {
    pub chord: Chord,
    pub name: String,
    pub action: Action,
}

// Serde 전용 구조체. 필드 오타는 역직렬화 오류로 처리한다.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default)]
    tray: TrayConfig,
    #[serde(default)]
    hotkeys: Vec<Entry>,
    #[serde(default)]
    groups: Vec<GroupEntry>,
}

/// 아이콘을 생략하면 실행 파일에 내장한 기본 아이콘을 사용한다.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrayConfig {
    pub icon: Option<PathBuf>,
}

impl TrayConfig {
    /// 상대 경로는 프로세스 작업 폴더가 아닌 hotkeys.toml 위치 기준이다.
    pub fn icon_path(&self, config_path: &Path) -> Option<PathBuf> {
        self.icon
            .as_ref()
            .filter(|path| !path.as_os_str().is_empty())
            .map(|path| {
                if path.is_absolute() {
                    path.clone()
                } else {
                    config_path.parent().unwrap_or(Path::new(".")).join(path)
                }
            })
    }
}

pub struct Settings {
    pub bindings: Vec<Binding>,
    pub tray: TrayConfig,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    trigger: String,
    text: Option<String>,
    type_keys: Option<String>,
    clipboard: Option<String>,
    send: Option<String>,
    exe: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GroupEntry {
    hotkey: String,
    name: String,
    steps: Vec<GroupStep>,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub name: String,
    pub steps: Vec<GroupStep>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupStep {
    pub name: String,
    pub program: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    #[serde(default)]
    pub wait: bool,
}

fn register_trigger(triggers: &mut HashSet<Chord>, trigger: &str) -> Result<Chord, String> {
    let chord = parse_chord(trigger)?;
    if chord.modifiers == 0 || chord.key == 0x7B {
        return Err(format!(
            "Use a modifier and avoid F12 in trigger {trigger:?}."
        ));
    }
    if !triggers.insert(chord) {
        return Err(format!("Duplicate trigger {trigger:?}."));
    }
    Ok(chord)
}

// 마지막 토큰이 주키다. 뒤에서부터 읽으면 앞쪽의 보조키를 순서와 무관하게 합칠 수 있다.
fn parse_chord(source: &str) -> Result<Chord, String> {
    let mut tokens = source
        .rsplit('+')
        .map(|token| token.trim().to_ascii_uppercase());
    // Option을 Result로 바꾸고 `?`로 실패를 즉시 반환한다. 오류 문구는 실패할 때만 만든다.
    let key = key_code(&tokens.next().unwrap_or_default())
        .ok_or_else(|| format!("Invalid key in {source:?}"))?;
    let mut modifiers = 0;
    for token in tokens {
        let bit = match token.as_str() {
            "ALT" => ALT,
            "CTRL" => CTRL,
            "SHIFT" => SHIFT,
            "WIN" => WIN,
            _ => return Err(format!("Unknown modifier {token:?} in {source:?}")),
        };
        // 이미 켜진 비트를 검사한 다음 현재 보조키를 비트마스크에 추가한다.
        if modifiers & bit != 0 {
            return Err(format!("Repeated modifier in {source:?}"));
        }
        modifiers |= bit;
    }
    Ok(Chord { modifiers, key })
}

// 영문 대문자와 숫자는 ASCII 값이 Win32 가상 키 코드와 같다.
fn key_code(name: &str) -> Option<u16> {
    if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() {
        return Some(u16::from(name.as_bytes()[0]));
    }
    // F1~F24는 연속된 코드다. 범위가 맞을 때만 F1의 코드에서 오프셋을 계산한다.
    if let Some(number) = name
        .strip_prefix('F')
        .and_then(|value| value.parse::<u16>().ok())
    {
        return (1..=24).contains(&number).then(|| 0x70 + number - 1);
    }
    Some(match name {
        "BACKSPACE" => 0x08,
        "TAB" => 0x09,
        "ENTER" => 0x0D,
        "ESC" | "ESCAPE" => 0x1B,
        "SPACE" => 0x20,
        "PAGEUP" => 0x21,
        "PAGEDOWN" => 0x22,
        "END" => 0x23,
        "HOME" => 0x24,
        "LEFT" => 0x25,
        "UP" => 0x26,
        "RIGHT" => 0x27,
        "DOWN" => 0x28,
        "INSERT" => 0x2D,
        "DELETE" => 0x2E,
        _ => return None,
    })
}

/// TOML 문법 검사에 이어 트리거와 동작의 의미를 검증한다.
pub fn parse(source: &str) -> Result<Settings, String> {
    let config: Config = toml::from_str(source).map_err(|error| error.to_string())?;
    if config.hotkeys.is_empty() && config.groups.is_empty() {
        return Err("Add at least one [[hotkeys]] or [[groups]] entry.".into());
    }

    let mut triggers = HashSet::new();
    let mut bindings = Vec::with_capacity(config.hotkeys.len() + config.groups.len());
    for entry in config.hotkeys {
        let chord = register_trigger(&mut triggers, &entry.trigger)?;
        // 각 트리거에는 한 동작만 연결한다.
        let action = match (entry.text, entry.send, entry.exe, entry.clipboard, entry.type_keys) {
            (Some(text), None, None, None, None) if !text.is_empty() => Action::Text(text),
            (None, Some(keys), None, None, None) => Action::Send(parse_chord(&keys)?),
            (None, None, Some(exe), None, None) if is_exe_path(&exe) => Action::Launch(exe),
            (None, None, Some(_), None, None) => {
                return Err(format!("Set an .exe file path for {:?}.", entry.trigger));
            }
            (None, None, None, Some(text), None) if !text.is_empty() && !text.contains('\0') => {
                Action::Clipboard(text)
            }
            (None, None, None, Some(_), None) => {
                return Err(format!("Clipboard text for {:?} must be non-empty and contain no NUL.", entry.trigger));
            }
            (None, None, None, None, Some(text))
                if (1..=512).contains(&text.len()) && text.bytes().all(|byte| (b' '..=b'~').contains(&byte)) =>
            {
                Action::TypeKeys(text)
            }
            (None, None, None, None, Some(_)) => {
                return Err(format!("type_keys for {:?} needs 1–512 printable ASCII characters; use text or clipboard for other input.", entry.trigger));
            }
            _ => {
                return Err(format!(
                    "Set exactly one non-empty text, type_keys, send, exe, or clipboard for {:?}.",
                    entry.trigger
                ))
            }
        };
        bindings.push(Binding {
            chord,
            name: entry.trigger,
            action,
        });
    }
    let mut group_names = HashSet::new();
    for group in config.groups {
        let name = group.name.trim().to_owned();
        if !valid_name(&group.name) || !group_names.insert(name.clone()) {
            return Err(format!("Invalid or duplicate group name {:?}.", group.name));
        }
        if group.steps.is_empty() {
            return Err(format!("Add at least one step to group {:?}.", group.name));
        }
        for (index, step) in group.steps.iter().enumerate() {
            if !valid_name(&step.name)
                || !is_exe_path(&step.program)
                || step.args.iter().any(|arg| arg.contains('\0'))
                || step.cwd.as_ref().is_some_and(|path| {
                    path.as_os_str().is_empty() || path.as_os_str().to_string_lossy().contains('\0')
                })
            {
                return Err(format!(
                    "Invalid name, .exe program, args, or cwd in group {:?}, step {}.",
                    group.name,
                    index + 1
                ));
            }
        }
        let chord = register_trigger(&mut triggers, &group.hotkey)?;
        bindings.push(Binding {
            chord,
            name: group.hotkey,
            action: Action::Group(Group {
                name,
                steps: group.steps,
            }),
        });
    }

    // 전체 트리거 집합이 완성된 뒤 전송 키와 비교해야 뒤쪽에 정의한 트리거도 잡을 수 있다.
    for binding in &bindings {
        if let Action::Send(output) = &binding.action {
            if triggers.contains(output) {
                return Err(format!(
                    "The output of {:?} is also a registered trigger.",
                    binding.name
                ));
            }
        }
    }
    Ok(Settings {
        bindings,
        tray: config.tray,
    })
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.chars().any(char::is_control)
}

fn is_exe_path(path: &Path) -> bool {
    !path.as_os_str().to_string_lossy().contains('\0')
        && path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_settings_preserve_old_configs_and_resolve_relative_paths() {
        let entry = "[[hotkeys]]\ntrigger = 'Ctrl+Alt+1'\ntext = 'x'";
        let legacy = parse(entry).unwrap();
        let config_path = std::env::temp_dir().join("Hotkeys").join("hotkeys.toml");
        assert!(legacy.tray.icon_path(&config_path).is_none());
        let configured = parse(&format!("[tray]\nicon = 'icons/custom.ico'\n{entry}")).unwrap();
        assert_eq!(configured.bindings.len(), 1);
        assert_eq!(
            configured.tray.icon_path(&config_path),
            Some(config_path.parent().unwrap().join("icons/custom.ico"))
        );
        let empty = parse(&format!("[tray]\nicon = ''\n{entry}")).unwrap();
        assert!(empty.tray.icon_path(&config_path).is_none());
        let absolute = std::env::temp_dir().join("custom.ico");
        assert_eq!(
            TrayConfig {
                icon: Some(absolute.clone())
            }
            .icon_path(&config_path),
            Some(absolute)
        );
        assert!(parse(&format!("[tray]\nicno = 'wrong.ico'\n{entry}")).is_err());
    }

    #[test]
    // 배포용 TOML을 컴파일 시 포함해 문서·예제와 실제 파서가 함께 동작하는지 확인한다.
    fn parses_the_shipped_configuration() {
        let bindings = parse(include_str!("../hotkeys.toml")).unwrap().bindings;
        assert_eq!(bindings.len(), 3);
        assert_eq!(
            bindings[0].chord,
            Chord {
                modifiers: CTRL | ALT,
                key: b'1'.into()
            }
        );
        assert_eq!(bindings[0].name, "Ctrl+Alt+1");
        assert!(matches!(&bindings[0].action, Action::Text(text) if text == "SELECT * FROM "));
        assert!(matches!(&bindings[1].action, Action::Send(chord) if chord.key == 0x74));
    }

    #[test]
    // 한글과 이모지 보존, 정규화 후 중복, 출력과 트리거의 충돌, 예약 키를 검증한다.
    fn accepts_unicode_text_and_rejects_conflicts() {
        let source = "[[hotkeys]]\ntrigger = 'Alt+Ctrl+K'\ntext = '한글 😀'\n";
        let bindings = parse(source).unwrap().bindings;
        assert!(matches!(&bindings[0].action, Action::Text(text) if text == "한글 😀"));
        assert_eq!(bindings[0].chord.modifiers, CTRL | ALT);
        assert!(parse(&format!(
            "{source}[[hotkeys]]\ntrigger = 'ctrl+alt+k'\ntext = 'x'"
        ))
        .is_err());
        assert!(parse(&format!(
            "{source}[[hotkeys]]\ntrigger = 'Ctrl+L'\nsend = 'Ctrl+Alt+K'"
        ))
        .is_err());
        assert!(parse("[[hotkeys]]\ntrigger = 'F5'\ntext = 'x'").is_err());
        assert!(parse("[[hotkeys]]\ntrigger = 'Ctrl+F12'\ntext = 'x'").is_err());
    }

    #[test]
    fn parses_clipboard_multiline_and_rejects_invalid_or_mixed_actions() {
        let prefix = "[[hotkeys]]\ntrigger = 'Ctrl+Alt+C'\n";
        let source = format!("{prefix}clipboard = \"한글 😀\\nSELECT * FROM T\"");
        let settings = parse(&source).unwrap();
        assert!(matches!(&settings.bindings[0].action, Action::Clipboard(text)
            if text == "한글 😀\nSELECT * FROM T"));

        for value in ["''", r#""before\u0000after""#] {
            assert!(parse(&format!("{prefix}clipboard = {value}")).is_err());
        }
        for field in ["text", "send", "exe"] {
            assert!(parse(&format!("{source}\n{field} = 'F5'")).is_err());
        }
    }

    #[test]
    fn type_keys_accepts_printable_ascii_only_and_rejects_mixed_actions() {
        let prefix = "[[hotkeys]]\ntrigger = 'Ctrl+Alt+9'\n";
        let source = format!("{prefix}type_keys = 'SELECT * FROM T WHERE ID < 10'");
        let settings = parse(&source).unwrap();
        assert!(matches!(&settings.bindings[0].action, Action::TypeKeys(value)
            if value == "SELECT * FROM T WHERE ID < 10"));
        for value in ["''", "'한글'", r#""one\ntwo""#, r#""one\ttwo""#] {
            assert!(parse(&format!("{prefix}type_keys = {value}")).is_err());
        }
        assert!(parse(&format!("{prefix}type_keys = '{}'", "a".repeat(512))).is_ok());
        assert!(parse(&format!("{prefix}type_keys = '{}'", "a".repeat(513))).is_err());
        for field in ["text", "send", "exe", "clipboard"] {
            assert!(parse(&format!("{source}\n{field} = 'F5'")).is_err());
        }
    }

    const GROUP: &str = r"
[[groups]]
name = 'CDD 작업 시작'
hotkey = 'Ctrl+Alt+F9'

[[groups.steps]]
name = '배포 준비'
program = 'cmd.exe'
args = ['/D', '/C', 'server.bat']
cwd = 'app'
wait = true

[[groups.steps]]
name = '로그 열기'
program = 'tools/logwatch.exe'
";

    #[test]
    fn parses_group_only_settings_in_step_order() {
        let settings = parse(GROUP).unwrap();
        let [binding] = settings.bindings.as_slice() else {
            panic!("expected one binding")
        };
        assert_eq!(binding.name, "Ctrl+Alt+F9");
        let Action::Group(group) = &binding.action else {
            panic!("expected a group")
        };
        assert_eq!(group.name, "CDD 작업 시작");
        assert_eq!(group.steps[0].name, "배포 준비");
        assert_eq!(group.steps[0].args, ["/D", "/C", "server.bat"]);
        assert_eq!(group.steps[0].cwd.as_deref(), Some(Path::new("app")));
        assert!(group.steps[0].wait);
        assert_eq!(group.steps[1].program, Path::new("tools/logwatch.exe"));
        assert!(!group.steps[1].wait);
    }

    #[test]
    fn rejects_group_trigger_conflicts_and_invalid_steps() {
        let conflict = "[[hotkeys]]\ntrigger = 'Alt+Ctrl+F9'\ntext = 'x'";
        assert!(parse(&format!("{GROUP}{conflict}")).is_err());
        let output_conflict = "[[hotkeys]]\ntrigger = 'Ctrl+K'\nsend = 'Ctrl+Alt+F9'";
        assert!(parse(&format!("{GROUP}{output_conflict}")).is_err());
        assert!(parse(&GROUP.replace("tools/logwatch.exe", "tool.bat")).is_err());
        assert!(parse(&GROUP.replace("wait = true", "wat = true")).is_err());
        assert!(parse("[[groups]]\nname = 'Empty'\nhotkey = 'Alt+F9'\nsteps = []").is_err());
    }

    #[test]
    fn accepts_portable_exe_paths_and_rejects_mixed_actions() {
        let source = r"[[hotkeys]]
trigger = 'Ctrl+Alt+4'
exe = 'C:\포터블 앱\OpenIDEA\openidea.EXE'";
        let bindings = parse(source).unwrap().bindings;
        assert!(matches!(&bindings[0].action, Action::Launch(path)
            if path == Path::new(r"C:\포터블 앱\OpenIDEA\openidea.EXE")));
        assert!(parse(&format!("{source}\nsend = 'F5'")).is_err());
        assert!(parse("[[hotkeys]]\ntrigger = 'Ctrl+Alt+4'\nexe = 'tool.cmd'").is_err());
        assert!(parse("[[hotkeys]]\ntrigger = 'Ctrl+Alt+4'\nexe = ''").is_err());
    }
}
