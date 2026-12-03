# Toy Everything

Rust로 만든 파일·폴더 이름 검색 도구입니다. 파일 본문을 읽거나 결과를 외부로 보내지 않습니다.

## Windows 포터블 사용

ZIP을 쓰기 가능한 폴더에 푸세요. ZIP의 `toy-everything.portable` 파일과 `toy-everything.exe`는 같은 폴더에 둡니다. EXE를 그냥 열면 폴더 검색 창이 나옵니다.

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

- 대소문자를 가리지 않습니다. 단일 패턴에서는 `*`(0자 이상), `?`(1자)를 쓸 수 있으며, 와일드카드가 없으면 부분 검색합니다. 검색 결과가 있으면 종료 코드 0, 없으면 1, 색인 또는 입력 오류면 2입니다. Windows 기본 `where.exe`와 달리 PATH 대신 저장된 NTFS 전체 색인을 검색합니다.
- 포터블 색인은 현재 작업 폴더가 아니라 **EXE 옆**에 `toy-everything-C.idx`, `toy-everything-D.idx`처럼 드라이브별로 저장됩니다. 빈 `toy-everything.portable` 파일이 없더라도 `--portable`을 두 명령에 각각 붙이면 같은 모드입니다. 그 외에는 `%LOCALAPPDATA%\ToyEverything`에 저장합니다.
- 색인에는 실제 로컬 파일명과 경로가 들어갑니다. 다른 사람과 ZIP을 공유할 땐 생성된 `.idx`를 넣지 마세요. 연결된 드라이브의 볼륨 일련번호가 색인과 맞지 않으면 해당 색인을 읽지 않습니다.
- [Microsoft NTFS MFT 열거 API](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_enum_usn_data)를 읽기 전용으로 사용합니다. 검색 시 원본 파일을 다시 순회하지 않습니다. 색인은 생성 시점의 스냅샷이니 최신 목록이 필요하면 `--index-ntfs`를 다시 실행하세요. 실시간 변경 반영, 드라이브 문자가 없는 볼륨, 모든 하드링크 별칭은 아직 지원하지 않습니다.

## 폴더 검색 화면

폴더 경로를 넣고 **폴더 색인 / 갱신**을 누른 뒤 파일명, `ext:java;sql`, `folder: logs`, `path:"work project\src"`로 검색하세요. 결과를 더블클릭하면 열립니다. 상위 폴더 열기와 경로 복사도 지원합니다. 처음 1,000건을 보여주며 심볼릭 링크와 하위 Windows 재분석 지점은 건너뜁니다. 이 화면은 지정 폴더를 메모리에 따로 색인하며, CLI의 NTFS 색인을 읽지는 않습니다.

## 빌드 및 테스트

~~~powershell
cd everything
cargo build --locked --release
cargo test --locked --no-default-features
cargo check --locked
~~~

실행 파일은 `target\release\toy-everything.exe`에 생성됩니다. 의존성이 미리 준비된 폐쇄망에서는 `--offline`을 붙이세요.
