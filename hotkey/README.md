# Hotkeys for Windows x64

`hotkeys.toml`과 같은 폴더에 둔 `hotkeys.exe`를 실행하세요. 설치 과정 없이 알림 영역에서 동작합니다.
아이콘이 보이지 않으면 작업 표시줄의 숨겨진 아이콘을 펼치세요.
아이콘을 우클릭하고 **Exit**를 선택하면 단축키 등록이 해제됩니다.

| 기본 단축키 | 동작 |
|---|---|
| Ctrl+Alt+1 | 현재 입력창에 `SELECT * FROM ` 입력 |
| Ctrl+Alt+2 | F5 전송 |
| Ctrl+Alt+3 | Ctrl+Shift+F 전송 |

`hotkeys.exe` 옆의 `hotkeys.toml`을 UTF-8로 편집·저장한 뒤 트레이의 **Reload settings**를 누르면
재시작 없이 변경된 설정을 읽습니다. 각 항목에 `text`, `type_keys`, `send`, `exe`, `clipboard` 중 하나를 지정하세요.

```toml
[[hotkeys]]
trigger = "Ctrl+Alt+4"
text = "조회 완료"

[[hotkeys]]
trigger = "Ctrl+Alt+5"
send = "Ctrl+Enter"

[[hotkeys]]
trigger = "Ctrl+Alt+6"
exe = 'C:\Portable\OpenIDEA\openidea.exe'
```

포터블 앱을 먼저 압축 해제하고 `exe`에 실행 파일을 지정하세요. Windows 경로를 작은따옴표로 감싸면 백슬래시를 그대로 쓸 수 있습니다. 상대 경로는 `hotkeys.toml`이 있는 폴더를 기준으로 해석하며, 작업 폴더는 EXE가 있는 폴더입니다.

트리거에는 Ctrl, Alt, Shift, Win 중 하나 이상을 붙입니다. 문자 A–Z, 숫자 0–9,
F1–F24, Tab, Enter, Space, Esc, Backspace, 방향키, Home, End, PageUp,
PageDown, Insert, Delete를 지정할 수 있습니다. Windows가 예약한 F12는 트리거에
쓸 수 없습니다. Windows나 다른 프로그램이 이미 트리거를 등록한 경우 시작 시
해당 조합을 표시합니다.

스캔코드로 입력하려면 별도 항목에 `type_keys`를 설정하세요.

```toml
[[hotkeys]]
trigger = "Ctrl+Alt+9"
type_keys = "SELECT * FROM "
```

`type_keys`는 활성 창의 키보드 배열에 맞춰 각 키의 누름과 뗌을 보냅니다.
영문 입력 모드에서 사용하세요. 한 줄의 영문·숫자·공백·ASCII 기호(최대 512자)만 지원하며,
자판에서 Shift만으로 입력할 수 없는 문자가 있으면 전체 입력을 취소합니다.
클립보드는 건드리지 않으며 Enter를 자동으로 누르지 않습니다.
Windows의 합성 입력이므로 실제 USB 키보드로 인식되거나 프로그램의 입력 제한을 우회하지 않습니다.
한글 또는 여러 줄을 넣으려면 `text`나 `clipboard`를 사용하세요.

`text`, `type_keys`, `send`는 단축키를 놓으면 포커스가 있는 창에 입력합니다. 대기 중 창이 바뀌면 그 입력을
취소합니다. Windows의 입력 권한 제한 때문에 일반 권한으로 실행한 Hotkeys는
관리자 권한으로 실행 중인 앱에 입력을 보낼 수 없습니다.

## 클립보드에 복사 (0.1.7)

```toml
[[hotkeys]]
trigger = "Ctrl+Alt+C"
clipboard = """
SELECT *
FROM MY_TABLE
"""
```

단축키를 누르면 기존 클립보드 내용이 설정한 문구로 바뀝니다. 원하는 창에서
직접 **Ctrl+V**로 붙여넣으세요. 자동 입력이나 붙여넣기는 하지 않습니다.
한글과 여러 줄을 지원합니다. 클립보드가 잠겨 복사에 실패하면 경고음이 납니다.

## 일회성 CLI 실행 (0.1.6)

설정 파일이나 트레이 없이 명령행에서 다음 동작을 직접 호출할 수 있습니다.

```powershell
# 기존 기본 알림창. --message도 --msg와 동일하게 사용할 수 있습니다.
.\hotkeys.exe run notify --title "배포 완료" --msg "정상 완료되었습니다."

# 호출 즉시 반환. 숨김 프로세스에서 GET을 보내며 전체 작업은 최대 5초입니다.
.\hotkeys.exe run url --url "http://localhost:8080/health"

# EXE 실행. -- 뒤의 인수를 실행 파일에 그대로 전달합니다.
.\hotkeys.exe run exe --path "C:\tools\ezterm.exe"
.\hotkeys.exe run exe --path "C:\tools\tool.exe" -- --config "C:\work\config.toml"
```

- `run notify`: 기존 Windows 알림창을 사용하며 확인할 때까지 실행됩니다. `--stdin`과 기존 `hotkeys.exe notify --message ...` 호출도 호환됩니다.
- `run url`: HTTP/HTTPS GET만 지원합니다. 명령은 별도 숨김 프로세스 생성 후 즉시 반환하며 응답·오류·상태 코드를 출력하지 않습니다. DNS·접속·헤더 대기를 합쳐 최대 5초 후 종료하고 본문은 읽지 않습니다. 재시도하지 않으며, 응답이 일찍 오면 먼저 종료합니다. URL에 공백이 있으면 `%20` 등으로 인코딩하세요.
- URL 호출의 종료 코드 0은 백그라운드 프로세스를 시작했다는 뜻이며 HTTP 성공을 뜻하지 않습니다. 서버가 요청을 처리했는지 보장하거나 확인하지 않습니다. HTTPS 인증서 검증은 유지합니다.
- `run exe`: 자식 프로그램을 시작한 후 바로 반환합니다. 경로의 공백·한글을 지원하며 `--` 뒤는 셸 명령으로 합치지 않습니다. 콘솔 프로그램의 출력은 버리고 GUI 프로그램은 정상적으로 열립니다. 상대 경로와 자식의 작업 폴더는 호출한 프로세스의 현재 폴더 기준입니다. 배치·셸 구문이 필요하면 `cmd.exe` 등 실행 파일을 명시하세요.
- 잘못된 인수나 자식 프로세스 시작 실패는 기존 오류창으로 알리고 종료 코드 1을 반환합니다. 비동기 URL의 네트워크 실패는 오류창을 띄우지 않습니다.
- `run`에 인수를 주어 실행하는 경우 트레이와 작업 묶음을 시작하지 않습니다. 인수 없는 기존 실행은 그대로 트레이를 시작합니다.

## 작업 묶음 실행

`hotkeys.toml`에 `[[groups]]`를 추가하고 트레이에서 **Reload settings**를 누르세요.
지정한 단축키 또는 **Run group** 메뉴에서 묶음을 실행할 수 있습니다.
묶음 이름과 단축키는 각각 고유해야 합니다. 기존 핫키의 `trigger`와도 단축키가 겹치면 안 됩니다.

```toml
[[groups]]
name = 'CDD 빌드와 배포'
hotkey = 'Ctrl+Alt+F9'

[[groups.steps]]
name = '빌드'
program = 'cmd.exe'
args = ['/D', '/C', 'mvnw.cmd', 'package']
cwd = 'C:\work\cdd'
wait = true

[[groups.steps]]
name = '배포'
program = 'cmd.exe'
args = ['/D', '/C', 'deploy.bat']
cwd = 'C:\work\cdd'
```

- 설정에 적힌 순서대로 프로그램을 시작합니다. `wait` 기본값은 `false`이며, 프로세스를 시작하면 바로 다음 단계로 넘어갑니다.
- `wait = true`는 프로세스가 종료 코드 0으로 끝나야 다음 단계로 넘어갑니다. 앱이나 서버처럼 계속 실행하는 단계는 기본값을 사용하세요.
- 실행을 시작할 수 없거나 대기하는 단계가 실패하면 묶음을 중단하고 단계 이름과 오류를 표시합니다. 단계 진행 중 같은 묶음을 다시 호출해도 중복 실행하지 않습니다.
- `program`에는 EXE 경로를 지정합니다. 경로가 포함된 상대 경로는 `hotkeys.toml` 기준이며, `cmd.exe`처럼 이름만 지정하면 Windows가 실행 파일을 검색합니다. 배치 파일은 예제처럼 `cmd.exe`를 통해 실행하세요.
- `cwd`는 각 단계의 작업 폴더입니다. 상대 경로는 `hotkeys.toml` 기준입니다. 생략하면 EXE 경로를 지정한 경우 그 EXE의 폴더를 사용하고, 이름만 지정한 경우 설정 파일 폴더를 사용합니다.

## 외부 스크립트에서 알림 띄우기

`notify` 명령을 호출하면 현재 Windows 데스크톱에 확인 팝업이 열립니다.
트레이 실행이나 `hotkeys.toml`이 필요 없으며, 확인을 누르면 알림 프로세스가 종료됩니다.
`--title`을 생략하면 제목은 `Hotkeys`입니다.

```powershell
Start-Process -FilePath .\hotkeys.exe -ArgumentList 'notify --title "배포 완료" --message "변경 파일 3개를 전송했습니다."' -Wait
```

여러 줄 본문은 `--stdin`으로 UTF-8 표준 입력을 전달하세요.

```powershell
cmd.exe /d /c '.\hotkeys.exe notify --title "배치 실행 결과" --stdin < result.txt'
```

위 예시의 `result.txt`는 UTF-8로 저장하세요.
입력 오류가 있으면 오류 팝업을 표시하고 종료 코드 1을 반환합니다.

## 트레이 아이콘

기본 아이콘은 **키캡 + 번개(1번 시안)**이며 EXE에 내장되어 있습니다.
별도 파일이 없어도 동작하며 16~256px 프레임으로 작은 트레이와 고해상도 화면을 지원합니다.

다른 아이콘을 쓰려면 `hotkeys.toml`의 **첫 번째 `[[hotkeys]]` 앞**에 설정하세요.

```toml
[tray]
icon = 'icons\my-hotkey.ico'

[[hotkeys]]
trigger = 'Ctrl+Alt+1'
text = 'SELECT * FROM '
```

절대 경로도 사용할 수 있습니다. 상대 경로는 `hotkeys.toml` 위치 기준이며
Windows 경로는 작은따옴표로 감싸세요. 파일 형식은 `.ico`입니다.
설정을 생략하거나 `icon`을 지우거나 빈 문자열로 두면 기본 아이콘을 사용합니다.
파일이 없거나 로드할 수 없으면 경고 후 내장 아이콘으로 실행합니다.
아이콘 변경도 **Reload settings**로 적용하세요. Explorer가 재시작돼도 같은 아이콘을 복원합니다.
이 설정은 알림 영역 아이콘에 적용되며 탐색기의 EXE 파일 아이콘을 바꾸지는 않습니다.

원본 도형은 `assets/hotkeys.svg`, 내장 파일은 `assets/hotkeys.ico`입니다.
재생성은 개발 환경에서 `pip install Pillow CairoSVG` 후
`python scripts/generate_tray_icon.py`로 수행합니다. 배포 PC에는 Python이 필요 없습니다.

## 소스 빌드

Windows x64에서 저장소의 `hotkey` 폴더로 이동한 뒤 PowerShell에서 실행하세요.

```powershell
cargo test --locked
cargo build --locked --release --target x86_64-pc-windows-msvc
Copy-Item ./hotkeys.toml ./target/x86_64-pc-windows-msvc/release/
./target/x86_64-pc-windows-msvc/release/hotkeys.exe
```

## 재시작 없는 설정 다시 읽기 · 일시정지

트레이 아이콘 우클릭 메뉴를 사용하세요.

| 메뉴 | 동작 |
|---|---|
| Open settings | hotkeys.toml 열기 |
| Reload settings | 저장한 단축키·동작·아이콘 설정 다시 읽기 |
| Run group | 설정에 등록된 작업 묶음 실행 |
| Pause hotkeys | 모든 핫키 등록과 대기 중 입력을 해제 |
| Resume hotkeys | 현재 설정으로 핫키 재등록 |
| Exit | 종료 |

설정 문법 오류나 새 단축키 충돌이 있으면 기존 단축키·동작을 유지하고 오류를 표시합니다.
일시정지 중에는 해당 조합을 다른 프로그램이 사용할 수 있습니다.
재개할 때 다른 프로그램이 단축키를 사용 중이면 부분 등록도 취소하고 일시정지를 유지합니다.
일시정지 상태는 트레이 툴팁의 **Hotkeys — Paused**로 확인합니다.
일시정지 중 Reload settings를 눌러도 자동 재개하지 않으며,
재시작하면 기본적으로 활성 상태로 시작합니다.
재설정·일시정지 전에 대기하던 입력과 오래된 단축키 이벤트는 실행하지 않습니다.
