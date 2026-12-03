# Toy Everything

Everything에서 영감을 받은 독립 Rust 데스크톱 검색 앱입니다. 검색 대상은 파일 이름과 경로이며 파일 본문은 읽지 않습니다. 검색 결과는 외부로 전송하지 않습니다.

## 실행

```powershell
cd everything
cargo run --locked --release
```

폴더 경로를 넣고 **폴더 색인 / 갱신**을 누른 뒤 검색어를 입력합니다. Windows에서는 `target\release\toy-everything.exe`로 실행할 수 있게 빌드합니다. 크레이트가 준비된 폐쇄망에서는 `cargo build --locked --release --offline`을 사용하세요.

- 파일명 일부: `account service` (두 단어 모두 포함)
- 확장자: `ext:java;sql`
- 폴더/파일: `folder: logs`, `file: ext:xml`
- 경로: `path:"work project\src"`
- 결과를 더블클릭하면 열립니다. 한 번 클릭한 뒤 상위 폴더 열기와 경로 복사를 할 수 있습니다.
- 한 번에 최대 1,000건을 표시합니다. 링크와 하위 Windows 재분석 지점은 따라가지 않습니다.

이 버전은 지정한 폴더만 백그라운드에서 읽고 메모리에 색인합니다. 자동 재검색, 색인 저장, NTFS 전체 드라이브 색인과 변경 감시는 포함하지 않습니다. 원본 Everything 수준의 전체 디스크 초기 색인과 실시간 갱신은 다음 단계에서 Windows의 [MFT 열거](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_enum_usn_data) 및 [USN 변경 저널](https://learn.microsoft.com/en-us/windows/win32/fileio/change-journal-operations)을 별도 백엔드로 붙여야 합니다.

```shell
cargo test --locked --no-default-features
cargo check --locked
```
