//! PL4 is scoped to explicit AI check, model listing and one ask.
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Read, Write},
    time::{Duration, Instant},
};

// 20,000 Unicode chars can use up to six bytes each in JSON plus headers.
const MAX_META: usize = 128_000;
const MAX_CONTEXT: usize = 1_000_000;
const MAX_IMAGE: usize = 5 * 1024 * 1024;
const MAX_REPLY: usize = 768 * 1024;
use crate::protocol::{write_upload_block, UPLOAD_BLOCK};

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "AI 요청 또는 응답 형식이 잘못됐습니다.",
    )
}

pub(crate) fn input(stdin: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut meta = Vec::new();
    stdin
        .take((MAX_META + 1) as u64)
        .read_until(b'\n', &mut meta)?;
    if meta.len() > MAX_META || !meta.ends_with(b"\n") {
        return Err(invalid());
    }
    let value: Value = serde_json::from_slice(&meta).map_err(|_| invalid())?;
    let size = value
        .get("size")
        .and_then(Value::as_u64)
        .filter(|n| *n <= MAX_IMAGE as u64)
        .ok_or_else(invalid)? as usize;
    let context = match value.get("context_size") {
        None => 0,
        Some(n) => n
            .as_u64()
            .filter(|n| *n > 0 && *n <= MAX_CONTEXT as u64)
            .ok_or_else(invalid)? as usize,
    };
    let old = meta.len();
    meta.resize(old + context + size, 0);
    stdin.read_exact(&mut meta[old..])?;
    Ok(meta)
}

fn receive(
    io: &mut (impl Read + Write + ?Sized),
    target: &mut [u8],
    deadline: Instant,
    mut between: impl FnMut(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    let mut done = 0;
    while done < target.len() {
        if Instant::now() > deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Pi AI 응답 시간 초과",
            ));
        }
        // Use a sized reference wrapper while still accepting dyn SerialPort.
        between(&mut &mut *io)?;
        match io.read(&mut target[done..]) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => done += n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn line(
    io: &mut (impl Read + Write + ?Sized),
    seconds: u64,
    mut between: impl FnMut(&mut dyn Write) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut result = Vec::new();
    let mut byte = [0];
    loop {
        receive(io, &mut byte, deadline, &mut between)?;
        if byte[0] == b'\n' {
            return Ok(result);
        }
        if result.len() >= 96 || !(32..=126).contains(&byte[0]) {
            return Err(invalid());
        }
        result.push(byte[0]);
    }
}

fn validate(line: &[u8], expected: &[u8]) -> io::Result<()> {
    if line == expected {
        return Ok(());
    }
    if let Some(code) = line.strip_prefix(b"ERR ") {
        let hint = match code {
            b"WIFI_OFFLINE" => "Pico Wi-Fi 연결을 확인하세요.",
            b"SENDER_OFFLINE" => "Pi 전송 프로그램의 실행 상태를 확인하세요.",
            b"AI_DISABLED" => "Pi의 COM AI가 꺼져 있습니다.",
            b"AI_CONFIG" => "Pi의 OpenRouter 설정을 확인하세요.",
            b"AI_REQUEST" => "질문·모델·이미지를 확인하세요.",
            b"AI_UPSTREAM" => "OpenRouter 호출에 실패했습니다.",
            b"AI_BUSY" => "다른 AI 요청을 처리 중입니다.",
            _ => "Pico/PI AI 버전과 연결을 확인하세요.",
        };
        return Err(io::Error::other(hint));
    }
    Err(invalid())
}

pub(crate) fn run(
    port: &mut (impl Read + Write + ?Sized),
    mode: &str,
    body: &[u8],
    cancelled: impl Fn() -> bool,
    mut event: impl FnMut(Value),
) -> io::Result<()> {
    port.write_all(
        match mode {
            "ai-check" => "PL4 CHECK\n".into(),
            "ai-models" => "PL4 MODELS\n".into(),
            "ai-ask" => format!("PL4 ASK {}\n", body.len()),
            _ => return Err(invalid()),
        }
        .as_bytes(),
    )?;
    if mode == "ai-check" {
        validate(&line(port, 6, |_| Ok(()))?, b"AI READY")?;
        event(json!({"type":"ready"}));
        return Ok(());
    }
    if mode == "ai-ask" {
        validate(&line(port, 6, |_| Ok(()))?, b"READY")?;
        let meta_bytes = body.iter().position(|&c| c == b'\n').ok_or_else(invalid)? + 1;
        for (i, chunk) in body.chunks(UPLOAD_BLOCK).enumerate() {
            if cancelled() {
                // Device aborts the incomplete frame on DTR close; no API
                // call can start until the explicit finish byte below.
                event(json!({"type":"cancelled"}));
                return Ok(());
            }
            write_upload_block(port, chunk)?;
            validate(&line(port, 6, |_| Ok(()))?, b"ACK")?;
            event(
                json!({"type":"progress","sent":((i*UPLOAD_BLOCK+chunk.len()).saturating_sub(meta_bytes))}),
            );
        }
        if cancelled() {
            port.write_all(b"X")?;
            event(json!({"type":"cancelled"}));
            return Ok(());
        }
        port.write_all(b"F")?;
        validate(&line(port, 6, |_| Ok(()))?, b"WORK")?;
        event(json!({"type":"waiting"}));
    }
    let mut stopped = false;
    let mut watch = |io: &mut dyn Write| {
        if mode == "ai-ask" && !stopped && cancelled() {
            stopped = true;
            io.write_all(b"X")?;
        }
        Ok(())
    };
    let header = line(port, 82, &mut watch)?;
    if header == b"CANCELLED" || stopped_after(&header, &cancelled) {
        event(json!({"type":"cancelled"}));
        return Ok(());
    }
    let Some(size) = header
        .strip_prefix(b"JSON ")
        .and_then(|n| std::str::from_utf8(n).ok())
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| (1..=MAX_REPLY).contains(n))
    else {
        return validate(&header, b"");
    };
    let mut response = vec![0; size];
    receive(
        port,
        &mut response,
        Instant::now() + Duration::from_secs(35),
        watch,
    )?;
    if cancelled() {
        event(json!({"type":"cancelled"}));
    } else {
        let value = serde_json::from_slice::<Value>(&response).map_err(|_| invalid())?;
        match mode {
            "ai-ask" if value.get("text").is_some_and(Value::is_string) => {
                event(json!({"type":"reply","text":value["text"]}));
            }
            "ai-models" if value.get("models").is_some_and(Value::is_array) => {
                event(json!({"type":"models","models":value["models"]}));
            }
            _ => return Err(invalid()),
        }
    }
    Ok(())
}

fn stopped_after(header: &[u8], cancelled: &impl Fn() -> bool) -> bool {
    !header.starts_with(b"JSON ") && cancelled()
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Device(io::Cursor<Vec<u8>>, Vec<u8>);
    impl Read for Device {
        fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
            self.0.read(data)
        }
    }
    impl Write for Device {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.1.extend(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    #[test]
    fn reads_context_and_current_image_without_consuming_cancel() {
        let mut cursor = io::Cursor::new(b"{\"size\":3,\"context_size\":2}\n[]imgCANCEL\n");
        let command = input(&mut cursor).unwrap();
        assert!(command.ends_with(b"[]img"));
        let mut remaining = String::new();
        cursor.read_to_string(&mut remaining).unwrap();
        assert_eq!(remaining, "CANCEL\n");
        assert!(input(&mut io::Cursor::new(
            b"{\"size\":0,\"context_size\":1000001}\n"
        ))
        .is_err());
    }

    #[test]
    fn reads_twenty_thousand_unicode_characters_and_bounds_meta() {
        for unit in ["한", "😀", "\u{1}"] {
            let goal = unit.repeat(20_000);
            let mut meta = serde_json::to_vec(&json!({"goal": goal, "size": 0})).unwrap();
            meta.push(b'\n');
            assert_eq!(input(&mut io::Cursor::new(&meta)).unwrap(), meta);
        }
        let mut too_large = vec![b' '; MAX_META];
        too_large.push(b'\n');
        assert!(input(&mut io::Cursor::new(too_large)).is_err());
    }

    #[test]
    fn request_and_response_frames_are_bounded() {
        let payload = b"{\"goal\":\"hi\",\"model\":\"x/y\",\"mime\":null,\"size\":0}\n";
        let response = b"{\"text\":\"hello\"}";
        let data = [
            format!("READY\nACK\nWORK\nJSON {}\n", response.len()).as_bytes(),
            response,
        ]
        .concat();
        let mut dev = Device(io::Cursor::new(data), vec![]);
        let mut events = vec![];
        run(&mut dev, "ai-ask", payload, || false, |e| events.push(e)).unwrap();
        assert_eq!(
            dev.1,
            [
                format!("PL4 ASK {}\n", payload.len()).as_bytes(),
                payload,
                b"F"
            ]
            .concat()
        );
        assert_eq!(events.last().unwrap()["text"], "hello");
        assert!(input(&mut io::Cursor::new(b"{\"size\":5242881}\n")).is_err());
    }
    #[test]
    fn ai_ask_matches_64_kib_ack_boundaries() {
        let mut payload = b"{}\n".to_vec();
        payload.resize(65_537, b'x');
        let reply = b"READY\nACK\nACK\nWORK\nJSON 13\n{\"text\":\"ok\"}";
        let mut dev = Device(io::Cursor::new(reply.to_vec()), vec![]);
        let mut progress = vec![];
        run(&mut dev, "ai-ask", &payload, || false, |event| {
            if event["type"] == "progress" {
                progress.push(event["sent"].as_u64().unwrap());
            }
        }).unwrap();
        assert_eq!(progress, [65_533, 65_534]);
        assert_eq!(dev.1, [b"PL4 ASK 65537\n".as_slice(), &payload, b"F"].concat());
    }

    #[test]
    fn early_cancel_does_not_commit() {
        let mut dev = Device(io::Cursor::new(b"READY\n".to_vec()), vec![]);
        let mut result = Value::Null;
        run(&mut dev, "ai-ask", b"{}\n", || true, |e| result = e).unwrap();
        assert_eq!(result["type"], "cancelled");
        assert_eq!(dev.1, b"PL4 ASK 3\n");
    }
}
