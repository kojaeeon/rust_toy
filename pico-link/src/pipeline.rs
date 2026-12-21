//! Fixed Dashboard pipeline notifications carried by the existing PL5 SEND path.
use serde::Deserialize;
use std::io::{self, Read, Write};

const UNKNOWN_TIME: &str = "미확인";
const TEST_TEXT: &str = "대시보드 텔레그램 테스트 알림";
const MAX_INPUT: u64 = 4096;
const MAX_NAME_CHARS: usize = 80;

#[derive(Deserialize)]
#[serde(untagged)]
enum Request {
    Notification(Notification),
    Test(Test),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Notification {
    id: String,
    name: String,
    start_kst: String,
    status: Status,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Test {
    id: String,
    test: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Failed,
    PartiallySucceeded,
    Succeeded,
    Canceled,
}

impl Status {
    fn label(&self) -> &'static str {
        match self {
            Self::Failed => "실패",
            Self::PartiallySucceeded => "부분 성공",
            Self::Succeeded => "성공",
            Self::Canceled => "취소",
        }
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "파이프라인 알림 입력 형식이 올바르지 않습니다.",
    )
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.contains(['\u{2028}', '\u{2029}'])
        && crate::telegram::safe_console_text(name) == name
}

fn valid_time(value: &str) -> bool {
    if value == UNKNOWN_TIME {
        return true;
    }
    // Enforce exactly YYYY-MM-DD HH:MM:SS (not Chrono's permissive widths).
    if value.len() != 19 {
        return false;
    }
    for (idx, byte) in value.bytes().enumerate() {
        let matches = match idx {
            4 | 7 => byte == b'-',
            10 => byte == b' ',
            13 | 16 => byte == b':',
            _ => byte.is_ascii_digit(),
        };
        if !matches {
            return false;
        }
    }
    value.as_bytes()[..4] != *b"0000"
        && value.as_bytes()[17] < b'6'
        && chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S").is_ok()
}

pub(crate) fn read_body(input: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(MAX_INPUT + 1).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_INPUT {
        return Err(invalid());
    }
    let request: Request = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    match request {
        Request::Test(Test { id, test: true }) => crate::telegram::send_body(&id, TEST_TEXT),
        Request::Notification(n) if valid_name(&n.name) && valid_time(&n.start_kst) => {
            let text = format!(
                "📢 이름: {}\n실행 시각: {}\n상태: {}",
                n.name,
                n.start_kst,
                n.status.label()
            );
            crate::telegram::send_body(&n.id, &text)
        }
        _ => Err(invalid()),
    }
}

pub(crate) fn deliver(
    port: &mut (impl Read + Write + ?Sized),
    body: &[u8],
    stdout: &mut impl Write,
) -> io::Result<()> {
    crate::telegram::send(port, body)?;
    stdout.write_all(b"QUEUED\n")?;
    stdout.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn body(value: &str) -> io::Result<Value> {
        Ok(serde_json::from_slice(&read_body(&mut value.as_bytes())?).unwrap())
    }

    #[test]
    fn formats_each_status_with_fixed_korean_labels() {
        for (status, label) in [
            ("failed", "실패"),
            ("partiallySucceeded", "부분 성공"),
            ("succeeded", "성공"),
            ("canceled", "취소"),
        ] {
            let input = json!({"id":"ado-42","name":"배포 검증","start_kst":"2028-02-29 15:04:01","status":status});
            assert_eq!(
                body(&input.to_string()).unwrap(),
                json!({
                    "id":"ado-42",
                    "text":format!("📢 이름: 배포 검증\n실행 시각: 2028-02-29 15:04:01\n상태: {label}")
                })
            );
        }
        assert!(body(r#"{"id":"a","name":"x","start_kst":"미확인","status":"failed"}"#).is_ok());
    }

    #[test]
    fn accepts_only_exact_shapes_and_fixed_test_text() {
        assert_eq!(
            body("{\"id\":\"dash-test_01\",\"test\":true}\r\n").unwrap(),
            json!({"id":"dash-test_01","text":TEST_TEXT})
        );
        for value in [
            r#"{"id":"a","test":false}"#,
            r#"{"id":"a","test":"true"}"#,
            r#"{"id":"a","test":true,"text":"other"}"#,
            r#"{"id":"a","test":true,"id":"b"}"#,
            r#"{"id":"a","test":true,"test":true}"#,
            r#"{"id":"a","name":"a","start_kst":"미확인","status":"failed","text":"other"}"#,
            r#"{"id":"a","name":"a","name":"b","start_kst":"미확인","status":"failed"}"#,
            r#"{"id":"a","name":"a","start_kst":"미확인","status":"failed","test":true}"#,
            r#"{"id":"a","name":"a","start_kst":"미확인","status":"running"}"#,
            r#"{"id":"a","name":"a","start_kst":"미확인","status":"cancelled"}"#,
            r#"{"id":"a.b","test":true}"#,
            r#"{"id":"a","test":true} {"id":"b","test":true}"#,
        ] {
            assert!(body(value).is_err(), "accepted {value:?}");
        }
        assert!(read_body(&mut b"{\"id\":\"\xff\",\"test\":true}".as_slice()).is_err());
        let mut oversized = br#"{"id":"a","test":true}"#.to_vec();
        oversized.resize(MAX_INPUT as usize + 1, b' ');
        assert!(read_body(&mut oversized.as_slice()).is_err());
    }

    #[test]
    fn rejects_control_bidi_multiline_and_invalid_calendar_dates() {
        for name in [
            "",
            " ",
            "bad\nname",
            "bad\tname",
            "bad\u{1b}name",
            "bad\u{2028}name",
            "bad\u{202e}name",
            "bad\u{2066}name",
            &"나".repeat(81),
        ] {
            assert!(
                body(
                    &json!({"id":"a","name":name,"start_kst":"미확인","status":"failed"})
                        .to_string()
                )
                .is_err(),
                "{name:?}"
            );
        }
        assert!(body(
            &json!({"id":"a","name":"나".repeat(80),"start_kst":"미확인","status":"failed"})
                .to_string()
        )
        .is_ok());
        for when in [
            "2027-02-29 15:04:01",
            "2028-2-29 15:04:01",
            "2028-02-29T15:04:01",
            "2028-02-29 24:00:00",
            "2028-02-29 15:04:60",
            "0000-01-01 01:01:01",
            "미확인 ",
        ] {
            assert!(
                body(
                    &json!({"id":"a","name":"job","start_kst":when,"status":"failed"}).to_string()
                )
                .is_err(),
                "{when:?}"
            );
        }
    }

    struct MockPort {
        recv: io::Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }
    impl Read for MockPort {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.recv.read(buf)
        }
    }
    impl Write for MockPort {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.sent.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn prints_one_acceptance_only_after_the_pi_queued_reply() {
        let frame = read_body(&mut br#"{"id":"job-42","test":true}"#.as_slice()).unwrap();
        let mut stdout = Vec::new();
        let mut port = MockPort {
            recv: io::Cursor::new(b"READY\nQUEUED\n".to_vec()),
            sent: Vec::new(),
        };
        deliver(&mut port, &frame, &mut stdout).unwrap();
        assert_eq!(stdout, b"QUEUED\n");
        assert_eq!(
            port.sent,
            [format!("PL5 SEND {}\n", frame.len()).as_bytes(), &frame].concat()
        );
        for reply in [
            b"ERR OFF\n".as_slice(),
            b"READY\nERR OFF\n",
            b"READY\n",
            b"READY\nSENT\n",
        ] {
            let mut stdout = Vec::new();
            let mut port = MockPort {
                recv: io::Cursor::new(reply.to_vec()),
                sent: Vec::new(),
            };
            assert!(deliver(&mut port, &frame, &mut stdout).is_err());
            assert!(stdout.is_empty());
        }
    }
}
