//! Explicit Dashboard Telegram history and sending on the existing data COM.
use crate::telegram::{self, MAX_BODY};
use serde::{Deserialize, Serialize};
use std::{
    fmt::Write as _,
    io::{self, Read, Write},
    time::{Duration, Instant},
};

const MAX_TEXT: usize = 1600;
const MAX_ITEMS: usize = 100;
const HISTORY_TIMEOUT: Duration = Duration::from_secs(10);
const PAGE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    In,
    Out,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Received,
    Queued,
    Sending,
    Sent,
    Failed,
    Canceled,
    Expired,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    seq: i64,
    direction: Direction,
    text: String,
    at: i64,
    status: Status,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    items: Vec<Row>,
    next_before: i64,
}

#[derive(Serialize)]
struct History {
    items: Vec<Row>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    id: String,
    text: String,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "PL5 채팅 데이터가 올바르지 않습니다.",
    )
}

fn bidi_or_separator(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub(crate) fn read_send_body(input: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    input.take((MAX_BODY + 1) as u64).read_to_end(&mut data)?;
    if data.len() > MAX_BODY {
        return Err(invalid());
    }
    let message: Message = serde_json::from_slice(&data).map_err(|_| invalid())?;
    if !telegram::valid_id(&message.id)
        || message.text.trim().is_empty()
        || message.text.len() > MAX_TEXT
        || message
            .text
            .chars()
            .any(|c| (c.is_control() && !matches!(c, '\n' | '\t')) || bidi_or_separator(c))
    {
        return Err(invalid());
    }
    let data = serde_json::to_vec(&message).map_err(io::Error::other)?;
    if data.len() > MAX_BODY {
        return Err(invalid());
    }
    Ok(data)
}

pub(crate) fn send(
    port: &mut (impl Read + Write + ?Sized),
    body: &[u8],
    stdout: &mut impl Write,
) -> io::Result<()> {
    telegram::send_chat(port, body)?;
    stdout.write_all(b"QUEUED\n")?;
    stdout.flush()
}

fn read_page(
    port: &mut (impl Read + Write + ?Sized),
    before: i64,
    deadline: Instant,
) -> io::Result<Page> {
    if Instant::now() >= deadline {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "PL5 채팅 목록 응답 시간 초과",
        ));
    }
    writeln!(port, "PL5 CHAT {before}")?;
    let page_deadline = deadline.min(Instant::now() + PAGE_TIMEOUT);
    let response = telegram::read_line(port, page_deadline)?;
    let Some(raw_len) = response.strip_prefix("CHAT ") else {
        return Err(telegram::reply_error(&response));
    };
    let size = raw_len
        .parse::<usize>()
        .ok()
        .filter(|&size| (1..=MAX_BODY).contains(&size) && size.to_string() == raw_len)
        .ok_or_else(invalid)?;
    let mut body = vec![0; size];
    telegram::read_until_size(port, &mut body, page_deadline)?;
    let page: Page = serde_json::from_slice(&body).map_err(|_| invalid())?;
    if page.items.len() > MAX_ITEMS {
        return Err(invalid());
    }
    let mut previous = (before > 0).then_some(before);
    for item in &page.items {
        if item.seq <= 0 || item.at < 0 || previous.is_some_and(|x| item.seq >= x) {
            return Err(invalid());
        }
        previous = Some(item.seq);
    }
    if page.next_before != 0
        && (page.next_before < 0
            || page
                .items
                .last()
                .is_none_or(|item| item.seq != page.next_before))
    {
        return Err(invalid());
    }
    Ok(page)
}

/// Additional escaping prevents a JSON line printed in a terminal from
/// displaying C1 direction/separator effects; the JSON data itself is preserved.
fn escape_display_sensitive(json: &str) -> String {
    let mut escaped = String::with_capacity(json.len());
    for c in json.chars() {
        if c.is_control() || bidi_or_separator(c) {
            let _ = write!(escaped, "\\u{:04x}", u32::from(c));
        } else {
            escaped.push(c);
        }
    }
    escaped
}

pub(crate) fn history(
    port: &mut (impl Read + Write + ?Sized),
    stdout: &mut impl Write,
) -> io::Result<()> {
    let deadline = Instant::now() + HISTORY_TIMEOUT;
    let mut before = 0;
    let mut items = Vec::new();
    // Any non-final page must contain >= 1 row and advance the cursor, so
    // at most MAX_ITEMS wire exchanges can succeed before the cap is hit.
    while items.len() < MAX_ITEMS {
        let page = read_page(port, before, deadline)?;
        items.extend(page.items.into_iter().take(MAX_ITEMS - items.len()));
        before = page.next_before;
        if before == 0 {
            break;
        }
    }
    let json = serde_json::to_string(&History { items }).map_err(io::Error::other)?;
    writeln!(stdout, "{}", escape_display_sensitive(&json))?;
    stdout.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    struct MockPort {
        recv: io::Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }

    impl MockPort {
        fn new(data: impl Into<Vec<u8>>) -> Self {
            Self {
                recv: io::Cursor::new(data.into()),
                sent: Vec::new(),
            }
        }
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

    fn page(rows: Vec<Value>, next: i64) -> Vec<u8> {
        let body = json!({ "items":rows, "next_before":next }).to_string();
        format!("CHAT {}\n{body}", body.len()).into_bytes()
    }

    fn row(seq: i64, text: &str) -> Value {
        json!({"seq":seq, "direction":"in", "text":text, "at":1797492260, "status":"received"})
    }

    #[test]
    fn returns_single_utf8_json_newest_first_after_pagination() {
        let expected = vec![
            row(7, "한글\n\u{009b}\u{202e}"),
            row(5, "older"),
            row(2, "oldest"),
        ];
        let mut port = MockPort::new(
            [
                page(expected[..2].to_vec(), 5),
                page(expected[2..].to_vec(), 0),
            ]
            .concat(),
        );
        let mut stdout = Vec::new();
        history(&mut port, &mut stdout).unwrap();
        assert_eq!(port.sent, b"PL5 CHAT 0\nPL5 CHAT 5\n");
        let stdout = String::from_utf8(stdout).unwrap();
        assert_eq!(stdout.lines().count(), 1);
        assert!(stdout.contains(r"\u009b\u202e"));
        assert_eq!(
            serde_json::from_str::<Value>(&stdout).unwrap(),
            json!({"items":expected})
        );
        let mut empty = MockPort::new(page(vec![], 0));
        let mut output = Vec::new();
        history(&mut empty, &mut output).unwrap();
        assert_eq!(output, b"{\"items\":[]}\n");
    }

    #[test]
    fn validates_frames_cursors_types_and_global_monotonic_order() {
        let pages = [
            page(vec![row(2, "x"), row(3, "y")], 0),
            page(vec![row(2, "x"), row(2, "y")], 0),
            page(vec![row(0, "x")], 0),
            page(vec![row(2, "x")], 3),
            page(vec![row(2, "x")], -2),
            page(vec![], 2),
            page(
                vec![json!({"seq":2,"direction":"in","text":"bad","at":0,"status":"other"})],
                0,
            ),
            page(
                vec![json!({"seq":2,"direction":"in","text":"bad","at":-1,"status":"received"})],
                0,
            ),
            [
                page(vec![row(2, "x")], 2),
                page(vec![row(2, "duplicate")], 0),
            ]
            .concat(),
            b"CHAT 4097\n".to_vec(),
            b"CHAT 01\nX".to_vec(),
            b"CHAT 12\n{}".to_vec(),
            b"ERR OFF\n".to_vec(),
        ];
        for data in pages {
            let mut port = MockPort::new(data);
            let mut stdout = Vec::new();
            assert!(history(&mut port, &mut stdout).is_err());
            assert!(stdout.is_empty());
        }
    }

    #[test]
    fn stops_after_one_hundred_items_without_an_extra_request() {
        let mut data = Vec::new();
        let mut expected_wire = Vec::new();
        for page_idx in 0..5_i64 {
            let cursor = 120 - 20 * page_idx;
            writeln!(
                &mut expected_wire,
                "PL5 CHAT {}",
                if page_idx == 0 { 0 } else { cursor }
            )
            .unwrap();
            let rows = (cursor - 20..cursor)
                .rev()
                .map(|seq| row(seq, "x"))
                .collect();
            data.extend(page(rows, cursor - 20));
        }
        let mut port = MockPort::new(data);
        let mut stdout = Vec::new();
        history(&mut port, &mut stdout).unwrap();
        let response: Value = serde_json::from_slice(&stdout).unwrap();
        assert_eq!(response["items"].as_array().unwrap().len(), MAX_ITEMS);
        assert_eq!(port.sent, expected_wire);
    }

    #[test]
    fn send_enforces_exact_fields_byte_limits_and_console_controls() {
        for value in [
            r#"{"id":"a","text":"\u001b[31m"}"#,
            r#"{"id":"a","text":"\u202e"}"#,
            r#"{"id":"a","text":"x\r"}"#,
            r#"{"id":"a","text":"\n\t  "}"#,
            r#"{"id":"a","text":"x","text":"y"}"#,
            r#"{"id":"a","text":"x","test":true}"#,
            r#"{"id":"a","id":"b","text":"x"}"#,
            r#"{"id":"../x","text":"valid"}"#,
        ] {
            assert!(read_send_body(&mut value.as_bytes()).is_err(), "{value}");
        }
        let too_long = json!({"id":"a","text":"가".repeat(534)}).to_string();
        assert!(read_send_body(&mut too_long.as_bytes()).is_err());
        let exact = json!({"id":"a","text":format!("{}x", "가".repeat(533))}).to_string();
        assert!(read_send_body(&mut exact.as_bytes()).is_ok());
        let text = json!({"id":"a","text":format!("{}\n\t한글", "x".repeat(10))});
        let body = read_send_body(&mut text.to_string().as_bytes()).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), text);
        let mut bigger_input = text.to_string().into_bytes();
        bigger_input.resize(MAX_BODY + 1, b' ');
        assert!(read_send_body(&mut bigger_input.as_slice()).is_err());
    }

    #[test]
    fn writes_queued_only_after_ready_and_pi_acceptance() {
        let body = read_send_body(&mut br#"{"id":"abc","text":"hello"}"#.as_slice()).unwrap();
        let mut port = MockPort::new(b"READY\nQUEUED\n".as_slice());
        let mut stdout = Vec::new();
        send(&mut port, &body, &mut stdout).unwrap();
        assert_eq!(stdout, b"QUEUED\n");
        assert_eq!(
            port.sent,
            [format!("PL5 CHAT_SEND {}\n", body.len()).as_bytes(), &body].concat()
        );
        for reply in [
            b"ERR OFF\n".as_slice(),
            b"READY\nERR OFF\n",
            b"READY\nSENT\n",
            b"READY\n",
        ] {
            let mut port = MockPort::new(reply);
            let mut stdout = Vec::new();
            assert!(send(&mut port, &body, &mut stdout).is_err());
            assert!(stdout.is_empty());
        }
    }
}
