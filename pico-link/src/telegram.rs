//! PL5 bounded wire codec and local opt-in/replay state. No remote code execution.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(crate) const MAX_BODY: usize = 4096;
const CHECK_TIMEOUT: Duration = Duration::from_secs(2);
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_LEDGER: usize = 4096;
const RETENTION_SECS: u64 = 86_400;
const MAX_STATE: u64 = 800_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ack {
    Ok,
    Rejected,
    Failed,
}

impl Ack {
    fn wire(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Rejected => "REJECTED",
            Self::Failed => "FAILED",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "OK" => Some(Self::Ok),
            "REJECTED" => Some(Self::Rejected),
            "FAILED" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Pending {
    pub(crate) id: String,
    pub(crate) operation: Operation,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    Notify(String),
    Status,
    Signal(String),
    Reject,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Poll {
    Off,
    Empty,
    Command(Pending),
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "PL5 프레임이 올바르지 않습니다.",
    )
}

pub(crate) fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

pub(crate) fn read_until_size(
    port: &mut (impl Read + ?Sized),
    mut output: &mut [u8],
    deadline: Instant,
) -> io::Result<()> {
    while !output.is_empty() {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "PL5 응답 시간 초과",
            ));
        }
        match port.read(output) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => output = &mut output[n..],
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                ) =>
            {
                ()
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub(crate) fn read_line(port: &mut (impl Read + ?Sized), deadline: Instant) -> io::Result<String> {
    let mut output = Vec::new();
    loop {
        let mut byte = [0];
        read_until_size(port, &mut byte, deadline)?;
        if byte[0] == b'\n' {
            return String::from_utf8(output).map_err(|_| invalid());
        }
        if output.len() >= 96 || !(b' '..=b'~').contains(&byte[0]) {
            return Err(invalid());
        }
        output.push(byte[0]);
    }
}

pub(crate) fn reply_error(reply: &str) -> io::Error {
    if let Some(code) = reply.strip_prefix("ERR ").filter(|code| valid_id(code)) {
        io::Error::other(format!("PL5 ERR {code}"))
    } else {
        invalid()
    }
}

pub(crate) fn safe_console_text(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !matches!(*c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect()
}

pub(crate) fn send_body(id: &str, text: &str) -> io::Result<Vec<u8>> {
    if !valid_id(id) || text.trim().is_empty() || text.len() > MAX_BODY {
        return Err(invalid());
    }
    let body = serde_json::to_vec(&json!({"id":id,"text":text})).map_err(|_| invalid())?;
    if body.len() > MAX_BODY {
        return Err(io::Error::other(
            "PL5 JSON은 UTF-8 기준 최대 4096바이트입니다.",
        ));
    }
    Ok(body)
}

pub(crate) fn send(port: &mut (impl Read + Write + ?Sized), body: &[u8]) -> io::Result<()> {
    send_frame(port, body, "SEND")
}

pub(crate) fn send_chat(port: &mut (impl Read + Write + ?Sized), body: &[u8]) -> io::Result<()> {
    send_frame(port, body, "CHAT_SEND")
}

fn send_frame(port: &mut (impl Read + Write + ?Sized), body: &[u8], verb: &str) -> io::Result<()> {
    if !(1..=MAX_BODY).contains(&body.len()) {
        return Err(invalid());
    }
    writeln!(port, "PL5 {verb} {}", body.len())?;
    let ready = read_line(port, Instant::now() + CHECK_TIMEOUT)?;
    if ready != "READY" {
        return Err(reply_error(&ready));
    }
    port.write_all(body)?;
    let reply = read_line(port, Instant::now() + SEND_TIMEOUT)?;
    if reply == "QUEUED" {
        Ok(())
    } else {
        Err(reply_error(&reply))
    }
}

pub(crate) fn poll(port: &mut (impl Read + Write + ?Sized)) -> io::Result<Poll> {
    port.write_all(b"PL5 POLL\n")?;
    let deadline = Instant::now() + CHECK_TIMEOUT;
    let line = read_line(port, deadline)?;
    match line.as_str() {
        "EMPTY" => return Ok(Poll::Empty),
        "ERR OFF" => return Ok(Poll::Off),
        _ => (),
    }
    let Some(count) = line.strip_prefix("CMD ") else {
        return Err(reply_error(&line));
    };
    let size = count
        .parse::<usize>()
        .ok()
        .filter(|&size| (1..=MAX_BODY).contains(&size) && size.to_string() == count)
        .ok_or_else(invalid)?;
    let mut body = vec![0; size];
    read_until_size(port, &mut body, deadline)?;
    let value: Value = serde_json::from_slice(&body).map_err(|_| invalid())?;
    let id = value["id"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or_else(invalid)?;
    let args = value["args"].as_object();
    let operation = match value["op"].as_str() {
        Some("notify") => args
            .filter(|args| args.len() == 1)
            .and_then(|args| args.get("text"))
            .and_then(Value::as_str)
            .map(safe_console_text)
            .filter(|text| !text.trim().is_empty())
            .map(Operation::Notify)
            .unwrap_or(Operation::Reject),
        Some("status") if args.is_some_and(|args| args.is_empty()) => Operation::Status,
        Some("signal") => crate::signal::decode_command(&body)
            .map(Operation::Signal)
            .unwrap_or(Operation::Reject),
        _ => Operation::Reject,
    };
    Ok(Poll::Command(Pending {
        id: id.into(),
        operation,
    }))
}

pub(crate) fn ack(
    port: &mut (impl Read + Write + ?Sized),
    id: &str,
    status: Ack,
) -> io::Result<()> {
    if !valid_id(id) {
        return Err(invalid());
    }
    writeln!(port, "PL5 ACK {id} {}", status.wire())?;
    let reply = read_line(port, Instant::now() + CHECK_TIMEOUT)?;
    if reply == "ACK" {
        Ok(())
    } else {
        Err(reply_error(&reply))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Switch {
    pub(crate) enabled: bool,
    generation: u64,
}

#[derive(Default)]
struct State {
    switch: Switch,
    handled: BTreeMap<String, (u64, Ack)>,
}

pub(crate) struct Store {
    file: PathBuf,
    lock: PathBuf,
}

impl Store {
    pub(crate) fn new(dir: &Path, port: &str) -> Self {
        Self {
            file: dir.join(format!("{port}.json")),
            lock: dir.join(format!("{port}.lock")),
        }
    }

    fn lock(&self) -> io::Result<File> {
        fs::create_dir_all(self.lock.parent().ok_or_else(invalid)?)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&self.lock)?;
        lock.lock()?;
        Ok(lock)
    }

    fn load(&self) -> io::Result<State> {
        let file = match File::open(&self.file) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(State::default()),
            Err(err) => return Err(err),
        };
        let mut bytes = Vec::new();
        file.take(MAX_STATE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_STATE {
            return Err(invalid());
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let mut state = State {
            switch: Switch {
                enabled: value["enabled"].as_bool().ok_or_else(invalid)?,
                generation: value["generation"].as_u64().ok_or_else(invalid)?,
            },
            handled: BTreeMap::new(),
        };
        let ledger = value["handled"].as_object().ok_or_else(invalid)?;
        if ledger.len() > MAX_LEDGER {
            return Err(invalid());
        }
        for (id, entry) in ledger {
            if !valid_id(id) {
                return Err(invalid());
            }
            let saved_at = entry["time"].as_u64().ok_or_else(invalid)?;
            let ack = entry["ack"]
                .as_str()
                .and_then(Ack::parse)
                .ok_or_else(invalid)?;
            state.handled.insert(id.clone(), (saved_at, ack));
        }
        Ok(state)
    }

    fn save(&self, state: &State) -> io::Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(self.file.parent().ok_or_else(invalid)?)?;
        let mut ledger = serde_json::Map::new();
        for (id, &(time, ack)) in &state.handled {
            ledger.insert(id.clone(), json!({"time": time, "ack": ack.wire()}));
        }
        serde_json::to_writer(
            temp.as_file_mut(),
            &json!({"enabled": state.switch.enabled, "generation": state.switch.generation, "handled": ledger}),
        ).map_err(io::Error::other)?;
        temp.as_file().sync_all()?;
        temp.persist(&self.file).map_err(|err| err.error)?;
        Ok(())
    }

    pub(crate) fn switch(&self) -> io::Result<Switch> {
        let _lock = self.lock()?;
        Ok(self.load()?.switch)
    }

    pub(crate) fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        let _lock = self.lock()?;
        let mut state = self.load()?;
        if state.switch.enabled != enabled {
            state.switch.enabled = enabled;
            state.switch.generation = state.switch.generation.checked_add(1).ok_or_else(invalid)?;
            self.save(&state)?;
        }
        Ok(())
    }

    /// Hold the local setting lock while dispatching the local-only action.
    /// First persist FAILED as a crash-safe reservation: lost ACK or a crash
    /// cannot cause a potentially already-displayed notice to run again.
    pub(crate) fn process(
        &self,
        expected: Switch,
        pending: &Pending,
        apply: impl FnOnce(&Operation) -> io::Result<()>,
    ) -> io::Result<Option<Ack>> {
        let _lock = self.lock()?;
        let mut state = self.load()?;
        if !expected.enabled || state.switch != expected {
            return Ok(None);
        }
        if !valid_id(&pending.id) {
            return Err(invalid());
        }
        // The immutable receipt itself is the durable dedup record. It can
        // recover a lost ACK even after a crash between publication and reply,
        // without recording signal content in the session ledger.
        if matches!(pending.operation, Operation::Signal(_)) {
            return Ok(Some(if apply(&pending.operation).is_ok() {
                Ack::Ok
            } else {
                Ack::Failed
            }));
        }
        if let Some((_, ack)) = state.handled.get(&pending.id) {
            return Ok(Some(*ack));
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_secs();
        state
            .handled
            .retain(|_, (time, _)| now.saturating_sub(*time) <= RETENTION_SECS);
        if state.handled.len() >= MAX_LEDGER {
            return Err(io::Error::other("PL5 중복 방지 기록이 가득 찼습니다."));
        }
        let initial = if pending.operation == Operation::Reject {
            Ack::Rejected
        } else {
            Ack::Failed
        };
        state.handled.insert(pending.id.clone(), (now, initial));
        self.save(&state)?;
        if initial == Ack::Rejected || apply(&pending.operation).is_err() {
            return Ok(Some(initial));
        }
        state.handled.insert(pending.id.clone(), (now, Ack::Ok));
        self.save(&state)?;
        Ok(Some(Ack::Ok))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Serial {
        input: io::Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }
    impl Serial {
        fn new(bytes: impl AsRef<[u8]>) -> Self {
            Self {
                input: io::Cursor::new(bytes.as_ref().into()),
                ..Self::default()
            }
        }
    }
    impl Read for Serial {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            self.input.read(output)
        }
    }
    impl Write for Serial {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.sent.write(data)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    fn frame(body: &str) -> Vec<u8> {
        format!("CMD {}\n{body}", body.len()).into_bytes()
    }
    fn pending(id: &str, operation: Operation) -> Pending {
        Pending {
            id: id.into(),
            operation,
        }
    }

    #[test]
    fn wire_send_counts_utf8_bytes_and_requires_ready_then_queued() {
        let body = send_body("m-123", "한글\n테스트").unwrap();
        let mut port = Serial::new(b"READY\nQUEUED\n");
        send(&mut port, &body).unwrap();
        assert_eq!(
            port.sent,
            [format!("PL5 SEND {}\n", body.len()).as_bytes(), &body].concat()
        );
        let mut refused = Serial::new(b"ERR OFF\n");
        assert!(send(&mut refused, &body).is_err());
        assert_eq!(
            refused.sent,
            format!("PL5 SEND {}\n", body.len()).into_bytes()
        );
        assert!(send_body("invalid\n", "test").is_err());
        assert!(send_body("test", &"a".repeat(MAX_BODY)).is_err());
    }

    #[test]
    fn poll_accepts_bounded_commands_and_ack_uses_only_safe_id() {
        let mut port = Serial::new(frame(
            r#"{"id":"c_123","op":"notify","args":{"text":"한글\u001b\u202e[31m"}}"#,
        ));
        assert_eq!(
            poll(&mut port).unwrap(),
            Poll::Command(pending("c_123", Operation::Notify("한글[31m".into())))
        );
        assert_eq!(port.sent, b"PL5 POLL\n");
        assert_eq!(poll(&mut Serial::new(b"EMPTY\n")).unwrap(), Poll::Empty);
        assert_eq!(poll(&mut Serial::new(b"ERR OFF\n")).unwrap(), Poll::Off);
        let mut port = Serial::new(b"ACK\n");
        assert!(ack(&mut port, "c\nPL5 POLL", Ack::Ok).is_err());
        assert!(port.sent.is_empty());
        ack(&mut port, "c_123", Ack::Ok).unwrap();
        assert_eq!(port.sent, b"PL5 ACK c_123 OK\n");
    }

    #[test]
    fn poll_never_runs_unlisted_or_malformed_ops() {
        for body in [
            r#"{"id":"x","op":"shell","args":{"text":"whoami"}}"#,
            r#"{"id":"x","op":"status","args":{"text":"not allowed"}}"#,
            r#"{"id":"x","op":"notify","args":{"text":123}}"#,
        ] {
            assert_eq!(
                poll(&mut Serial::new(frame(body))).unwrap(),
                Poll::Command(pending("x", Operation::Reject))
            );
        }
        assert_eq!(
            poll(&mut Serial::new(frame(
                r#"{"id":"x","op":"status","args":{}}"#
            )))
            .unwrap(),
            Poll::Command(pending("x", Operation::Status))
        );
        for broken in [
            b"CMD 4097\n".as_slice(),
            b"CMD 3\n{",
            b"CMD 01\nX",
            b"ERR \x1b\n",
        ] {
            assert!(poll(&mut Serial::new(broken)).is_err());
        }
    }

    #[test]
    fn signal_protocol_acks_only_a_durable_matching_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let pico_root = dir.path().join("PicoLink");
        let store = Store::new(&pico_root.join("telegram"), "COM4");
        let command = Poll::Command(pending("sig-1-12", Operation::Signal("ods.prepare".into())));
        let mut wire = Serial::new(frame(
            r#"{"id":"sig-1-12","op":"signal","args":{"kind":"ods.prepare"}}"#,
        ));
        assert_eq!(poll(&mut wire).unwrap(), command);
        let Poll::Command(pending) = command else {
            unreachable!()
        };
        let apply = |op: &Operation| {
            let Operation::Signal(kind) = op else {
                unreachable!()
            };
            crate::signal::store(&pico_root, &pending.id, kind)
        };

        let off = store.switch().unwrap();
        assert_eq!(
            store.process(off, &pending, |_| panic!("OFF")).unwrap(),
            None
        );
        let receipt = pico_root.join("script-signals/sig-1-12.json");
        assert!(!receipt.exists());
        store.set_enabled(true).unwrap();
        let switch = store.switch().unwrap();
        assert_eq!(
            store.process(switch, &pending, apply).unwrap(),
            Some(Ack::Ok)
        );
        let bytes = fs::read(&receipt).unwrap();
        let reopened = Store::new(&pico_root.join("telegram"), "COM4");
        assert_eq!(
            reopened.process(switch, &pending, apply).unwrap(),
            Some(Ack::Ok)
        );
        let conflicting = Pending {
            id: pending.id.clone(),
            operation: Operation::Signal("ods.changed".into()),
        };
        assert_eq!(
            reopened.process(switch, &conflicting, apply).unwrap(),
            Some(Ack::Failed)
        );
        assert_eq!(fs::read(&receipt).unwrap(), bytes);
        assert_eq!(
            poll(&mut Serial::new(frame(
                r#"{"id":"sig-1-12","op":"signal","args":{"kind":"ods.prepare","text":"other"}}"#
            )))
            .unwrap(),
            Poll::Command(Pending {
                id: pending.id.clone(),
                operation: Operation::Reject
            })
        );
    }

    #[test]
    fn off_by_default_and_changed_switch_invalidates_previous_poll() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path(), "COM4");
        assert!(!store.switch().unwrap().enabled);
        store.set_enabled(true).unwrap();
        let prior = store.switch().unwrap();
        store.set_enabled(false).unwrap();
        store.set_enabled(true).unwrap();
        assert!(store
            .process(prior, &pending("x", Operation::Status), |_| panic!(
                "stale command"
            ))
            .unwrap()
            .is_none());
        assert!(!Store::new(dir.path(), "COM5").switch().unwrap().enabled);
    }

    #[test]
    fn persists_first_result_and_never_replays_after_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path(), "COM4");
        store.set_enabled(true).unwrap();
        let switch = store.switch().unwrap();
        let accepted = pending("ok", Operation::Status);
        let failed = pending("failed", Operation::Notify("test".into()));
        let rejected = pending("bad", Operation::Reject);
        assert_eq!(
            store.process(switch, &accepted, |_| Ok(())).unwrap(),
            Some(Ack::Ok)
        );
        assert_eq!(
            store
                .process(switch, &failed, |_| Err(io::Error::other("console")))
                .unwrap(),
            Some(Ack::Failed)
        );
        assert_eq!(
            store
                .process(switch, &rejected, |_| panic!("unlisted operation"))
                .unwrap(),
            Some(Ack::Rejected)
        );
        let store = Store::new(dir.path(), "COM4");
        for (pending, ack) in [
            (accepted, Ack::Ok),
            (failed, Ack::Failed),
            (rejected, Ack::Rejected),
        ] {
            assert_eq!(
                store
                    .process(switch, &pending, |_| panic!("duplicate"))
                    .unwrap(),
                Some(ack)
            );
        }
    }
}
