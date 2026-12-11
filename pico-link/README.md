# pico-link 0.5.3 · Windows x64

Pico 2 W를 거쳐 Windows와 라즈베리파이 사이에서 파일을 한 건씩 수동으로 주고받는 로컬 CLI입니다. Pico USB의 데이터 COM만 사용합니다. 예전 포트 목록과 PING/PONG도 그대로입니다.

- [Windows x64 포터블 ZIP](https://raw.githubusercontent.com/kojaeeon/move/main/portable/pico-link/pico-link-0.5.3-windows-x64.zip)
- [ZIP 무결성 확인용 체크섬](https://raw.githubusercontent.com/kojaeeon/move/main/portable/pico-link/pico-link-0.5.3-windows-x64.zip.sha256)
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
