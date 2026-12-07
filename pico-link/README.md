# pico-link

Windows에서 Pico의 USB 시리얼(COM) 연결을 확인하는 Rust 명령줄 도구입니다. 관리자 권한 요청, 드라이버 설치, 보안 설정 변경, 자동 전송 반복, 네트워크 연결은 하지 않습니다.

## Windows x64 포터블

- [ZIP 다운로드](portable/pico-link-0.2.0-windows-x64.zip?raw=1)
- [SHA-256](portable/pico-link-0.2.0-windows-x64.zip.sha256)

## 사용법

USB 장치 테스트가 허용된 PC에서 일반 권한으로 실행하세요. 터미널에서:

~~~powershell
.\pico-link.exe list
.\pico-link.exe ping --port COM3
~~~

- `list`는 COM 포트와 Windows에서 식별된 USB 제품 정보를 표시하며 포트를 열지 않습니다. Pico를 연결하기 전후로 비교해 실제 **데이터 포트**를 고르세요. 개발용 콘솔과 다른 번호일 수 있습니다.
- `ping`은 지정한 포트 하나만 **115200 baud, 8N1, 흐름 제어 없음**으로 엽니다. 데이터 포트 연결을 알리는 DTR이 켜집니다. 사용 중인 다른 장치에는 실행하지 마세요.
- `OPEN_OK`는 포트 열기 성공, `PONG`은 왕복 성공입니다. `OPEN_FAILED`면 번호·점유·드라이버·정책을 확인하세요. `NO_PONG`은 포트를 열었지만 응답을 받지 못한 경우이며 정책에 의해 차단됐다는 뜻은 아닙니다.

## Pico 쪽에 필요한 동작

이 프로젝트는 **PC용**입니다. Pico 펌웨어는 포함하지 않고 기존 키보드·마우스 동작도 변경하지 않습니다. Pico의 별도 USB CDC 데이터 포트에서 바이트 `PING\n`을 받으면 `PONG\n` 또는 `PONG\r\n`으로 답해야 합니다. 현재 펌웨어에 응답 기능이 없으면 COM 포트가 열려도 `PONG`은 나오지 않습니다. 도구는 입력 버퍼를 비운 뒤 한 번만 요청하며 응답을 최대 약 2초 기다립니다.

| 종료 코드 | 의미 |
|---|---|
| 0 | 목록 조회 또는 PING/PONG 성공 |
| 2 | 인수 오류 |
| 3 | 포트 열기·목록 조회 실패 또는 Windows 아님 |
| 4 | 포트를 열었으나 전송·응답 확인 실패 |

## 빌드·테스트

~~~powershell
cd pico-link
cargo test --locked
cargo build --locked --release
~~~

빌드 결과는 `target/release/pico-link.exe`입니다. 자동 테스트는 가짜 포트로 정상 응답, 잘못된 응답, 타임아웃, 읽기·쓰기 오류를 확인합니다. 실제 Pico 왕복은 응답 펌웨어를 연결한 Windows에서 별도로 검증해야 합니다.

## 승인 파일 1개 수신 (0.2.0 시제품)

- **수신만 지원**합니다. Pico의 `CIRCUITPY` 루트에 직접 놓은 `pico-approved.bin` 하나, 1~1024바이트만 읽습니다. 다른 경로의 파일, Wi-Fi 중계, 명령 실행, 자동 저장은 지원하지 않습니다.
- Raspberry Pi에서 [Pico 펌웨어 안내](https://github.com/kojaeeon/kja_pi/blob/main/docs/pico-firmware.md)의 업데이트 절차로 새 `usb_ping.py`를 설치하세요. 테스트용 파일의 원본 SHA-256 값은 Pico에서 받은 값이 아니라 Pi의 원본에서 따로 확인하세요.
- Windows에서 출력할 폴더로 이동해 예를 들어 다음과 같이 실행합니다. COM 번호와 해시는 실제 값으로 바꾸세요.

~~~powershell
.\pico-link.exe list
.\pico-link.exe receive --port COM4 --sha256 <원본의64자리SHA256>
~~~

파일 이름·크기·예상 해시·저장 위치가 표시됩니다. 맞으면 대화형 터미널에서 `YES`를 입력하세요. 일치할 때만 `pico-approved.bin`을 새로 만들고, 끊김·타임아웃·해시 불일치면 파일을 저장하지 않습니다. 같은 이름이 있으면 덮어쓰지 않습니다. 파일을 열거나 실행하지 않습니다.
