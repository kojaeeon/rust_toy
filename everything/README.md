# Toy Everything

Rust로 만든 파일·폴더 이름 검색 도구입니다. 파일 본문을 읽거나 결과를 외부로 보내지 않습니다.

## Windows 포터블 사용

ZIP을 쓰기 가능한 폴더에 푸세요. ZIP의 `toy-everything.portable` 파일과 `toy-everything.exe`는 같은 폴더에 둡니다. EXE를 그냥 열면 폴더 검색 창이 나옵니다.

## 관리자 권한 없이 폴더 색인하기

일반 PowerShell에서 실행합니다. 다음 두 명령의 색인과 검색 모두 관리자 권한이 필요 없습니다.

~~~powershell
.\toy-everything.exe --index-folder 'C:\작업'
.\toy-everything.exe where '*.sql'
~~~

- **C: 전체를 훑으려면** `.\toy-everything.exe --index-folder C:`를 입력하세요. 인수 `C:`는 현재 폴더가 아니라 C: 루트로 해석합니다. 읽을 수 있는 하위 폴더까지 확인하며 첫 색인은 오래 걸릴 수 있습니다. 회사 PC에서는 필요한 작업 폴더만 먼저 지정하는 것을 권장합니다.
- 접근 제한 폴더의 내부, 정션·심볼릭 링크는 건너뜁니다. 폴더 색인은 파일명과 경로만 저장합니다.
- 폴더를 여러 개 지정할 수 있습니다. 예: `.\toy-everything.exe --index-folder 'C:\작업' 'D:\자료'`. 재실행하면 이번에 지정한 폴더들로 **폴더 색인 전체를 교체**합니다. 도중에 오류가 나서 색인을 마치지 못하면 이전 색인은 그대로 남습니다.
- 포터블에서는 **EXE와 같은 폴더**의 `toy-everything-folders.idx`에 저장됩니다. `where`는 폴더 색인과 기존 NTFS 드라이브 색인을 함께 읽고, 같은 경로가 두 번 나오지 않게 합니다. 파일을 추가하거나 이동한 뒤 최신 검색 결과가 필요하면 색인을 다시 만드세요.

## 관리자 권한으로 NTFS 전체 색인하기

관리자 PowerShell에서 최초 전체 색인을 만듭니다.

~~~powershell
.\toy-everything.exe --index-ntfs       # 연결된 로컬 NTFS 드라이브 전부
.\toy-everything.exe --index-ntfs C: D: # 지정한 NTFS 드라이브만 다시 색인
~~~

이후 일반 PowerShell에서도 검색할 수 있습니다. 경로만 표준 출력으로 나와 파이프로 넘길 수 있습니다.

~~~powershell
.\toy-everything.exe where java.exe
.\toy-everything.exe where '*.sql'
.\toy-everything.exe where 'C:\work\*.xml'
.\toy-everything.exe where 'folder: 프로젝트'
.\toy-everything.exe where '*.jar' | Select-Object -First 20
~~~

- 대소문자를 가리지 않습니다. 단일 패턴에서는 `*`(0자 이상), `?`(1자)를 쓸 수 있으며, 와일드카드가 없으면 부분 검색합니다. 검색 결과가 있으면 종료 코드 0, 없으면 1, 색인 또는 입력 오류면 2입니다. Windows 기본 `where.exe`와 달리 PATH 대신 저장된 폴더 및 NTFS 색인을 검색합니다.
- 포터블 색인은 현재 작업 폴더가 아니라 **EXE 옆**에 `toy-everything-C.idx`, `toy-everything-D.idx`처럼 드라이브별로 저장됩니다. 빈 `toy-everything.portable` 파일이 없더라도 `--portable`을 두 명령에 각각 붙이면 같은 모드입니다. 그 외에는 `%LOCALAPPDATA%\ToyEverything`에 저장합니다.
- 색인에는 실제 로컬 파일명과 경로가 들어갑니다. 다른 사람과 ZIP을 공유할 땐 생성된 `.idx`를 넣지 마세요. 연결된 드라이브의 볼륨 일련번호가 색인과 맞지 않으면 해당 색인을 읽지 않습니다.
- [Microsoft NTFS MFT 열거 API](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_enum_usn_data)를 읽기 전용으로 사용합니다. 검색 시 원본 파일을 다시 순회하지 않습니다. 색인은 생성 시점의 스냅샷이니 최신 목록이 필요하면 `--index-ntfs`를 다시 실행하세요. 실시간 변경 반영, 드라이브 문자가 없는 볼륨, 모든 하드링크 별칭은 아직 지원하지 않습니다.

## 폴더 검색 화면

폴더 경로를 넣고 **폴더 색인 / 갱신**을 누른 뒤 파일명, `ext:java;sql`, `folder: logs`, `path:"work project\src"`로 검색하세요. 결과를 더블클릭하면 열립니다. 상위 폴더 열기와 경로 복사도 지원합니다. 처음 1,000건을 보여주며 심볼릭 링크와 하위 Windows 재분석 지점은 건너뜁니다. 이 화면은 지정 폴더를 메모리에 따로 색인하며, CLI가 저장한 색인을 읽지는 않습니다.

## 빌드 및 테스트

~~~powershell
cd everything
cargo build --locked --release
cargo test --locked --no-default-features
cargo check --locked
~~~

실행 파일은 `target\release\toy-everything.exe`에 생성됩니다. 의존성이 미리 준비된 폐쇄망에서는 `--offline`을 붙이세요.

## 문제가 있을 때

- **색인이 없다고 나오면**: 먼저 `--index-folder` 또는 `--index-ntfs`를 실행하세요. 포터블 모드에서 `.portable` 파일과 EXE가 함께 있는지도 확인하세요.
- **EXE 옆에 색인을 쓰지 못하면**: ZIP을 문서 폴더처럼 현재 계정이 쓸 수 있는 곳에 다시 푸세요.
- **예전에 있던 결과가 계속 나오면**: 색인은 스냅샷입니다. 같은 폴더나 드라이브를 다시 색인하세요.
