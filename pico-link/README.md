# pico-link 0.6.5 · Windows x64

Pico 2 W를 거쳐 Windows와 라즈베리파이 사이에서 파일을 한 건씩 수동으로 주고받는 로컬 CLI입니다. Pico USB의 데이터 COM만 사용합니다. 예전 포트 목록과 PING/PONG도 그대로입니다.

- [이전 0.5.3 Windows x64 포터블 ZIP](https://raw.githubusercontent.com/kojaeeon/move/main/portable/pico-link/pico-link-0.5.3-windows-x64.zip)
- [이전 0.5.3 ZIP 체크섬](https://raw.githubusercontent.com/kojaeeon/move/main/portable/pico-link/pico-link-0.5.3-windows-x64.zip.sha256)
- [Pi 송신기 및 Pico 펌웨어 설치 안내](https://github.com/kojaeeon/kja_pi/blob/main/docs/pico-firmware.md#파일당-200-mb로-업데이트-picolink-053)

## 사용 순서

Pi에서 전송할 파일을 등록하고 송신기를 켭니다. 전체 경로가 허용된 장비에서만 사용하세요. Pi와 Pico 사이의 전송은 암호화되지 않으므로 승인된 사설 Wi-Fi에서만 사용합니다.

포터블 ZIP을 쓰기 가능한 폴더에 압축 해제한 다음 PowerShell에서 다음과 같이 실행합니다.

~~~powershell
.\pico-link.exe list
.\pico-link.exe ping --port COM4
.\pico-link.exe files --port COM4
.\pico-link.exe receive --port COM4 --id F0123456789AB
~~~

COM 번호와 ID는 실제 값으로 바꿉니다. `files`는 Pi에 등록한 파일만 보여줍니다. `receive`는 파일명·크기·저장 위치를 확인하고 대화형 터미널에서 `YES`를 입력해야 시작합니다. SHA-256 입력은 없습니다. 출력 예시:

~~~text
[12:41:03] 수신 시작: 테스트결과.csv (131072 B)
    65536 / 131072 B (50%) · 16.0 KiB/s
[12:41:11] 저장 완료: C:\portable\pico-link\received\테스트결과.csv (8.0초)
~~~

여기서 속도는 예시입니다. 크기와 CRC32가 맞으면 EXE 옆 `received\`에 저장합니다. CRC32는 전송 오류를 탐지하며 출처나 파일의 안전성을 확인하지 않습니다. 같은 이름은 덮어쓰지 않고, 오류 시 최종 파일은 만들지 않습니다. 파일당 200 MB(200,000,000바이트)·동시 한 건의 시험판으로, 명령 실행·임의 폴더 조회·자동 재시도·이어받기는 없습니다.

기존 고정 파일 테스트는 [0.2.0 ZIP](portable/pico-link-0.2.0-windows-x64.zip?raw=1)을 사용하세요. 0.5.3은 최신 펌웨어 및 Pi 송신기와 함께 사용합니다.

## 빌드 및 검증

~~~sh
cargo test --locked
cargo build --release --locked
~~~

Rust 테스트는 목록 검증, 파일명 제한, 바이너리 저장, CRC 오류, 중단, 덮어쓰기 방지를 확인합니다. Pi 송신기와 Pico 가상 시리얼을 연결한 테스트로 1 KiB, 128 KiB, 1 MiB를 검증했고, 웹 등록과 Rust 수신기는 각각 200 MB 경계값까지 테스트했습니다. 이 버전의 실제 Windows/Pico 전송 속도와 HID 동시 동작은 아직 확인하지 않았습니다.

## Windows에서 Pi로 보내기

이 방향도 허용되는 장비에서만 사용합니다. Pi 송신기를 기존 옵션에 `--inbox "$HOME/pico-link/inbox"`를 추가해 재시작합니다. 기본값으로는 Windows에서 보내는 기능이 꺼져 있습니다.

~~~powershell
.\pico-link.exe send --port COM4 --file "C:\전송용\시험.txt"
~~~

파일명, 크기, 대상 COM을 확인하고 `YES`를 입력하세요. 보내는 동안 Pi가 받은 바이트 수와 속도를 표시하고, Pi가 검사·저장을 마친 응답을 받아야 완료가 표시됩니다. 최대 200 MB이고 같은 이름은 덮어쓰지 않습니다. 자동 전송, PC 폴더 탐색, 실행은 없습니다. 기존 수신과 같은 승인된 사설 Wi-Fi를 사용하며 그 구간은 암호화하지 않습니다. 최종 응답을 받기 직전에 연결이 끊기면 재전송하기 전에 Pi의 inbox를 확인하세요.

## 0.5.0 · 대시보드 AI Chat

기존 ping/files/send/receive 명령은 그대로 사용할 수 있습니다.
대시보드에는 설치 프로그램 대신 이 포터블 pico-link.exe 경로를 등록하세요.
ai-check, ai-models, ai-ask는 대시보드용 JSON 이벤트 모드입니다.
질문과 이미지는 커맨드라인 인수가 아니라 프로세스의 표준 입력으로만 전달합니다.
텍스트(0.5.2 + 최신 Pi/Pico 기준 최대 20,000자) 및 PNG/JPG/WebP 이미지 한 장(최대 5 MiB), 텍스트 답변만 지원합니다.
Pi의 COM AI 접수는 기본 비활성이며, 전용 승인 환경에서만 활성화하세요.


## 0.5.3 · 파일당 200 MB

양방향 파일과 Pi 웹 Outbox 등록은 파일당 최대 200,000,000바이트입니다. 99 MB를 넘는 파일에는 Pi 서비스와 Pico의 `usb_outbox.py` 업데이트가 필요합니다. AI 이미지는 최대 5 MiB 그대로입니다.

## 0.5.2 · 긴 질문

요청 JSON 헤더를 최대 128,000바이트까지 읽습니다. 2만 자 질문과 기존 대화 맥락·이미지 제한을 함께 지원하려면 Pi의 `app/pico_ai.py`와 Pico의 `usb_outbox.py`도 갱신하세요.

## 0.5.1 · AI Chat 대화 맥락

대시보드에서 이전 질문·답변 텍스트(최대 1,000,000바이트)를 포함하는
`ai-ask-context`를 추가했습니다. 이전 이미지는 넣지 않으며 현재 질문의
이미지 한 장만 별도로 전송합니다. 맥락 전송은 대시보드, Pi 서비스,
Pico의 `usb_outbox.py` 업데이트가 필요합니다. 기존 파일 송수신과
단발 `ai-ask`는 그대로 사용할 수 있습니다.

## PL5 · 텔레그램 중계

**기존 데이터 COM만** 사용합니다. Pi 웹에서 중계를 연결·활성화해야 송수신할 수 있습니다. Windows는 Telegram에 직접 접속하지 않습니다.

~~~powershell
.\pico-link.exe telegram-status --port COM4
.\pico-link.exe telegram-test --port COM4
.\pico-link.exe telegram-send --port COM4
.\pico-link.exe telegram-on --port COM4
.\pico-link.exe telegram-watch --port COM4
# 다른 터미널에서 즉시 로컬 명령 수신을 끄려면:
.\pico-link.exe telegram-off --port COM4
~~~

- 로컬 PC 명령 수신은 **기본 OFF**이며, 사용자와 COM 포트별로 설정을 저장합니다. `telegram-on`은 수신만 허용하고 자동 실행이나 부팅 등록은 하지 않습니다. `telegram-watch`를 별도로 실행하거나 `telegram-poll`로 한 번 확인하세요.
- `telegram-watch`는 앞에서 실행되는 명령입니다. Ctrl+C는 감시 프로그램만 종료하고 설정을 바꾸지 않습니다. 다른 터미널에서 `telegram-off`를 실행하면 앞서 읽은 명령도 처리 직전에 차단하고 감시는 다음 확인 때 종료합니다.
- 감시는 COM 핸들을 조회/응답 중에만 열며, 대기 중에는 닫습니다. 같은 COM을 파일 및 AI가 사용 중이면 기다렸다 다시 조회합니다. 다른 프로그램에서 COM 사용 중 오류가 나면 잠시 후 다시 시도하거나 감시를 먼저 종료하세요.
- `telegram-send`는 입력한 한 줄, `telegram-test`는 고정 테스트 알림만 `YES` 확인 후 Pi로 보냅니다. 로컬 수신 OFF여도 송신할 수 있지만 Pi 웹 중계는 켜져 있어야 합니다. `QUEUED`는 Pi 접수이며 텔레그램 발송 완료가 아닙니다.
- 수신은 일반 텍스트 알림과 고정 상태 확인만 지원합니다. 임의 명령, 키보드/마우스 제어, 파일, 화면이나 기기 상태 수집은 이 경로에 없습니다. 명령 ID와 처리 결과만 `%LOCALAPPDATA%\PicoLink\telegram`에 저장하며, 본문·봇 토큰은 저장하지 않습니다. ACK가 끊겨 재전달돼도 같은 ID를 다시 처리하지 않습니다.
- 중계를 끈 동안 Pi가 버린 대기 명령은 되살리지 않습니다. Windows에서만 꺼 둔 경우에는 Pi 전체 중계 상태가 바뀌지 않습니다.

## 0.6.1 · 대시보드 파이프라인 텔레그램 알림

대시보드에서 `pico-link.exe telegram-pipeline --port COM4`를 호출합니다. 표준 입력으로 **UTF-8 JSON 한 건**(최대 4096바이트)을 보내고 입력을 닫습니다. 데이터 COM을 사용하며, 텔레그램 수신 감시를 실행하거나 Windows 명령 수신을 켤 필요가 없습니다. Pi 웹의 전체 중계가 연결·활성화돼 있어야 합니다.

~~~json
{"id":"ado-50011234567","name":"Dashboard Windows 빌드","start_kst":"2026-12-17 17:30:05","status":"failed"}
~~~

- 일반 알림은 위 네 필드만 받습니다. `id`는 ASCII 영문·숫자·밑줄·하이픈 1~64자, `name`은 줄바꿈·제어문자 없는 1~80자, `start_kst`는 유효한 `YYYY-MM-DD HH:MM:SS` 또는 `미확인`입니다. `status`는 `failed`, `partiallySucceeded`, `succeeded`, `canceled` 중 하나입니다.
- 메시지에는 **이름 / 실행 시각 / 상태**만 들어갑니다. 테스트 입력 `{"id":"dash-test-1","test":true}`는 고정 문구 **대시보드 텔레그램 테스트 알림**을 보냅니다. 임의 본문·키·토큰·수신자 주소는 입력할 수 없습니다.
- Pi의 실제 접수 응답을 받았을 때만 표준 출력에 `QUEUED` 한 줄과 성공 종료 코드를 반환합니다. 실제 텔레그램 발송 완료는 Pi 웹에서 확인합니다. 실패 시 표준 출력에는 성공 표시가 없고, 오류 및 실패 종료 코드가 반환됩니다.
- 동일한 실행 건을 재시도하면 같은 `id`를 사용하세요. 기존 Pico·Pi PL5 프레임을 그대로 사용하므로 0.6.0용 PL5 펌웨어 및 Pi 서버가 동작 중이면 별도 변경은 필요 없습니다.

## 0.6.2 · PL5 작업 신호 보관

등록한 텔레그램 1:1 채팅에서 `/list`로 공개 작업 키를 확인하고 `/run ods.prepare`처럼 **작업 키**를 보낼 수 있습니다. Pi 웹 중계와 PicoLink의 해당 COM 명령 수신을 둘 다 켜고, Windows에서 `telegram-watch --port COM4`를 직접 실행하거나 `telegram-poll --port COM4`로 한 번 확인하세요.

- 키는 영문 소문자로 시작하는 ASCII 영문 소문자·숫자이며 `.`, `_`, `-`로 구분할 수 있습니다. 구분 기호의 연속이나 끝 사용은 안 되며 최대 48자입니다. 명령문·스크립트·파일 경로·인수·인증 정보는 받지 않습니다.
- PicoLink는 **실행하지 않고** `%LOCALAPPDATA%\PicoLink\script-signals\<id>.json`에 `{"id":"sig-1-123","kind":"ods.prepare"}` 형태의 최대 1 KiB 영수증만 저장합니다. 기존 동일 ID와 내용이 같으면 중복 저장하지 않고, 내용 또는 파일명 대소문자가 다르면 덮어쓰지 않습니다.
- `OK`는 Windows에 기록을 저장했다는 뜻이며, Dashboard의 확인·실행 완료가 아닙니다. 유효한 신호를 저장하지 못하면 `FAILED`를 반환합니다. 폴더는 최대 10,000건을 보관하며 자동 삭제·이동하지 않습니다. Windows 로컬 수신이 OFF면 영수증을 만들지 않습니다.

## 0.6.3 · 대시보드 텔레그램 채팅

- `pico-link.exe telegram-history --port COM4`: Pi 웹에 연결·활성화된 텔레그램 1:1 대화의 최근 **최대 100건**을 최신순 UTF-8 JSON 한 줄 `{"items":[...]}`로 읽습니다. 각 항목은 `seq`, `direction`(`in`/`out`), `text`, `at`(Unix 초), `status`만 포함합니다. PC 수신 감시를 시작하거나 대기 명령을 소비하지 않습니다.
- `pico-link.exe telegram-chat-send --port COM4`: 대시보드의 명시적 보내기 동작에 연결합니다. 표준 입력으로 **UTF-8 JSON 한 건** `{"id":"dash-chat-123","text":"보낼 글"}`을 보내고 입력을 닫습니다. `id`는 ASCII 영문·숫자·밑줄·하이픈 1~64자, `text`는 LF·탭 이외의 제어문자와 방향 제어문자가 없는 최대 **1600 UTF-8 바이트**입니다. 요청 JSON은 최대 4096바이트입니다. 같은 발송을 재확인할 때는 동일 ID를 사용하세요.
- `QUEUED` 한 줄과 성공 종료 코드는 **Pi 접수**이며 실제 텔레그램 발송 완료가 아닙니다. 전송 상태는 다시 기록을 읽어 확인합니다. 실패나 비활성 상태일 때는 성공 표시 없이 오류를 반환합니다.
- 두 기능은 기존 데이터 COM을 쓰며, 해당 PL5 CHAT 프로토콜을 지원하는 최신 Pi와 Pico 펌웨어가 필요합니다. PC 명령 수신 스위치와 별개이고, 백그라운드 감시·자동 발송·명령 실행은 하지 않습니다.

## 0.6.4 · Pico/Pi 64 KiB 송신 호환

PC → Pi 파일 송신(PL3 PUT)과 AI 요청(PL4 ASK)의 ACK 간격을 64 KiB로 맞춥니다. Pi → PC 파일 수신 규약, CRC32, 파일당 200 MB 제한은 그대로입니다. Windows의 USB 포트에는 계속 최대 4 KiB씩 나눠 씁니다.

**64 KiB 규격인 Pico의 `usb_outbox.py`와 Pi의 전송 서비스가 함께 필요합니다.** 4 KiB 규격을 쓰는 장치에는 0.6.3을 유지하세요. 양쪽 규격이 다르면 전송이 멈출 수 있습니다. 새 EXE 적용 전에 테스트용 파일로 확인하세요. 실물 전송 속도는 별도 측정이 필요합니다.

## 0.6.5 · 실행 파일 버전 확인

`pico-link.exe --help` 첫 줄과 `pico-link.exe --version`에 Cargo 패키지 버전을 표시합니다. 파일 전송·AI·텔레그램 규격은 0.6.4와 동일합니다.
