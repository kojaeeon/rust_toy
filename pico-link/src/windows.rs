use crate::{outbox, protocol, telegram, Command, TelegramMode};
use chrono::Local;
use std::io::{self, IsTerminal, Seek, SeekFrom, Write};
use std::time::{Duration, Instant};

const BAUD: u32 = 115_200;
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) fn run(command: Command) -> u8 {
    match command {
        Command::List => match serialport::available_ports() {
            Ok(mut ports) => {
                ports.sort_by_key(|p| {
                    p.port_name
                        .get(3..)
                        .and_then(|s| s.parse::<u32>().ok())
                        .unwrap_or(u32::MAX)
                });
                if ports.is_empty() {
                    println!("NO_PORTS: Windows did not list any serial ports.");
                }
                for port in ports {
                    match port.port_type {
                        serialport::SerialPortType::UsbPort(usb) => {
                            print!("{}  USB {:04X}:{:04X}", port.port_name, usb.vid, usb.pid);
                            if let Some(product) = usb.product {
                                print!(
                                    "  {}",
                                    product
                                        .chars()
                                        .filter(|c| !c.is_control())
                                        .collect::<String>()
                                );
                            }
                            println!();
                        }
                        _ => println!("{}", port.port_name),
                    }
                }
                0
            }
            Err(e) => {
                eprintln!("LIST_FAILED: {e}");
                3
            }
        },
        Command::Ping(port) => {
            let mut connection = match open_port(&port) {
                Ok(connection) => connection,
                Err(e) => {
                    eprintln!("OPEN_FAILED {port}: {e}");
                    return 3;
                }
            };
            println!("OPEN_OK {port} ({BAUD} baud, 8N1)");
            if let Err(e) = connection.clear(serialport::ClearBuffer::Input) {
                eprintln!("INPUT_CLEAR_FAILED {port}: {e}");
                return 4;
            }
            match protocol::ping(&mut *connection, REPLY_TIMEOUT) {
                Ok(()) => {
                    println!("PONG");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    4
                }
            }
        }
        Command::Ai { mode, port } => ai_command(&mode, &port),
        Command::Telegram { mode, port } => telegram_command(mode, &port),
        Command::Files(port) => outbox_command(&port, None),
        Command::Receive { port, id } => outbox_command(&port, Some(&id)),
        Command::Send { port, file } => send_file(&port, file),
        Command::Help | Command::Version => unreachable!(),
    }
}

fn open_port(port: &str) -> serialport::Result<Box<dyn serialport::SerialPort>> {
    serialport::new(port, BAUD)
        .data_bits(serialport::DataBits::Eight)
        .parity(serialport::Parity::None)
        .stop_bits(serialport::StopBits::One)
        .flow_control(serialport::FlowControl::None)
        .dtr_on_open(true)
        .timeout(Duration::from_millis(100))
        .open()
}

fn clock() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

fn outbox_command(port: &str, id: Option<&str>) -> u8 {
    let mut connection = match open_port(port) {
        Ok(connection) => connection,
        Err(e) => {
            eprintln!("포트를 열지 못했습니다 ({port}): {e}");
            return 3;
        }
    };
    let result = (|| -> io::Result<()> {
        if id.is_some() && !io::stdin().is_terminal() {
            return Err(io::Error::other("대화형 터미널에서 YES로 확인해야 합니다"));
        }
        connection.clear(serialport::ClearBuffer::Input)?;
        let entries = outbox::files(&mut *connection)?;
        let Some(id) = id else {
            if entries.is_empty() {
                println!("등록된 파일이 없습니다.");
            }
            for item in entries {
                let time = chrono::DateTime::parse_from_rfc3339(&item.registered)
                    .map(|time| {
                        time.with_timezone(&Local)
                            .format("%Y-%m-%d %H:%M:%S")
                            .to_string()
                    })
                    .unwrap_or(item.registered);
                println!("{}  {} B  {time}  {}", item.id, item.size, item.name);
            }
            return Ok(());
        };
        let item = entries
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "등록된 파일 ID가 아닙니다"))?;
        let exe = std::env::current_exe()?;
        let directory = exe
            .parent()
            .ok_or_else(|| io::Error::other("EXE 폴더를 찾을 수 없습니다"))?
            .join("received");
        let path = directory.join(&item.name);
        outbox::ensure_absent(&path)?;
        println!("{} ({} B) → {}", item.name, item.size, path.display());
        print!("받으려면 YES: ");
        io::stdout().flush()?;
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        if input.trim() != "YES" {
            println!("취소했습니다.");
            return Ok(());
        }
        let started = Instant::now();
        println!("[{}] 수신 시작: {} ({} B)", clock(), item.name, item.size);
        let mut last = started;
        let mut count = 0;
        let mut printed = false;
        let terminal = io::stdout().is_terminal();
        let received = (|| {
            match std::fs::create_dir(&directory) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
            use std::os::windows::fs::MetadataExt;
            let meta = directory.symlink_metadata()?;
            if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
                return Err(io::Error::other("received가 일반 폴더가 아닙니다"));
            }
            outbox::receive(&mut *connection, item, &directory, |bytes| {
                count = bytes;
                if bytes == item.size || last.elapsed() >= Duration::from_millis(250) {
                    let rate = bytes as f64 / started.elapsed().as_secs_f64().max(0.001) / 1024.0;
                    let percent = if item.size == 0 {
                        100
                    } else {
                        bytes * 100 / item.size
                    };
                    if terminal {
                        print!("\r");
                    }
                    print!(
                        "    {bytes} / {} B ({percent}%) · {rate:.1} KiB/s       ",
                        item.size
                    );
                    if !terminal {
                        println!();
                    }
                    let _ = io::stdout().flush();
                    printed = true;
                    last = Instant::now();
                }
            })
        })();
        if terminal && printed {
            println!();
        }
        match received {
            Ok(path) => {
                println!(
                    "[{}] 저장 완료: {} ({:.1}초)",
                    clock(),
                    path.display(),
                    started.elapsed().as_secs_f64()
                );
                Ok(())
            }
            Err(e) => {
                eprintln!(
                    "[{}] 수신 실패: {count} / {} B ({:.1}초): {e}",
                    clock(),
                    item.size,
                    started.elapsed().as_secs_f64()
                );
                Err(io::Error::new(e.kind(), "파일이 저장되지 않았습니다"))
            }
        }
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            4
        }
    }
}

fn send_file(port: &str, file: String) -> u8 {
    let result = (|| -> io::Result<()> {
        if !io::stdin().is_terminal() {
            return Err(io::Error::other("대화형 터미널에서 YES로 확인해야 합니다"));
        }
        use std::{fs::File, os::windows::fs::MetadataExt, path::Path};
        let path = Path::new(&file).canonicalize()?;
        let name = path
            .file_name()
            .and_then(|part| part.to_str())
            .filter(|name| outbox::name_valid(name))
            .ok_or_else(|| io::Error::other("지원하지 않는 파일명입니다"))?;
        // Reject device paths and streaming sources; only ordinary disk files are sent.
        let source_meta = std::fs::symlink_metadata(Path::new(&file))?;
        if !source_meta.is_file() || source_meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("일반 파일 하나를 선택하세요 (링크 제외)"));
        }
        let mut source = File::open(&path)?;
        let size = source.metadata()?.len();
        if size > outbox::MAX_SIZE {
            return Err(io::Error::other("파일당 최대 200 MB까지 보낼 수 있습니다"));
        }
        println!("{} ({} B) → Pi inbox/{name} · {port}", path.display(), size);
        print!("반출이 승인된 파일이면 YES를 입력하세요: ");
        io::stdout().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        if answer.trim() != "YES" {
            println!("취소했습니다.");
            return Ok(());
        }

        let start = Instant::now();
        let mut last = start;
        let mut sent = 0;
        let mut progress_line = false;
        let tty = io::stdout().is_terminal();
        println!("[{}] 송신 시작: {name} ({size} B)", clock());
        let result = (|| {
            let crc = outbox::checksum(&mut source, size)?;
            source.seek(SeekFrom::Start(0))?;
            let mut serial = open_port(port)?;
            serial.set_timeout(Duration::from_millis(750))?;
            serial.clear(serialport::ClearBuffer::Input)?;
            let sending = Instant::now();
            outbox::upload(&mut *serial, &mut source, name, size, crc, |count| {
                sent = count;
                if count == size || last.elapsed() >= Duration::from_millis(250) {
                    let rate = count as f64 / sending.elapsed().as_secs_f64().max(0.001) / 1024.0;
                    if tty {
                        print!("\r");
                    }
                    print!(
                        "    {count} / {size} B ({}%) · {rate:.1} KiB/s       ",
                        count * 100 / size.max(1)
                    );
                    if !tty {
                        println!();
                    }
                    let _ = io::stdout().flush();
                    progress_line = true;
                    last = Instant::now();
                }
            })
        })();
        if tty && progress_line {
            println!();
        }
        match result {
            Ok(()) => println!(
                "[{}] Pi 저장 완료: {name} ({:.1}초)",
                clock(),
                start.elapsed().as_secs_f64()
            ),
            Err(e) => {
                eprintln!(
                    "[{}] 저장 미확인: {sent} / {size} B ({:.1}초)",
                    clock(),
                    start.elapsed().as_secs_f64()
                );
                return Err(e);
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            4
        }
    }
}

fn ai_command(mode: &str, port: &str) -> u8 {
    use serde_json::{json, Value};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    fn emit(value: Value) {
        println!("{value}");
        let _ = io::stdout().flush();
    }
    let result = (|| -> io::Result<()> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut body = Vec::new();
        if matches!(mode, "ai-ask" | "ai-ask-context") {
            if io::stdin().is_terminal() {
                return Err(io::Error::other("AI 질답은 대시보드에서 실행하세요."));
            }
            body = crate::ai::input(&mut io::stdin().lock())?;
            let signal = Arc::clone(&cancelled);
            std::thread::spawn(move || {
                let mut pipe = io::stdin().lock();
                let mut bytes = [0_u8; 7];
                use std::io::Read;
                if pipe.read_exact(&mut bytes).is_err() || &bytes == b"CANCEL\n" {
                    signal.store(true, Ordering::Release);
                }
            });
        }
        let mut device = open_port(port).map_err(|_| {
            io::Error::other("COM 포트를 열 수 없습니다. 포트 번호 또는 사용 중인지 확인하세요.")
        })?;
        device.clear(serialport::ClearBuffer::Input)?;
        protocol::ping(&mut *device, REPLY_TIMEOUT).map_err(|e| io::Error::other(e.to_string()))?;
        emit(json!({"type":"link"}));
        crate::ai::run(
            &mut *device,
            if mode == "ai-ask-context" {
                "ai-ask"
            } else {
                mode
            },
            &body,
            || cancelled.load(Ordering::Acquire),
            emit,
        )
    })();
    if let Err(error) = result {
        emit(json!({"type":"error","message":error.to_string()}));
        return 4;
    }
    0
}

fn telegram_command(mode: TelegramMode, port: &str) -> u8 {
    match telegram_command_inner(mode, port) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("텔레그램: {error}");
            4
        }
    }
}

fn telegram_command_inner(mode: TelegramMode, port: &str) -> io::Result<()> {
    use std::{io::BufRead, path::PathBuf};

    const POLL_INTERVAL: Duration = Duration::from_millis(2500);
    const MAX_BACKOFF: Duration = Duration::from_secs(15);

    if mode == TelegramMode::History {
        let mut serial = open_port(port)?;
        serial.clear(serialport::ClearBuffer::Input)?;
        return crate::chat::history(&mut *serial, &mut io::stdout().lock());
    }
    if mode == TelegramMode::ChatSend {
        if io::stdin().is_terminal() {
            return Err(io::Error::other(
                "채팅 알림 입력은 대시보드에서 전달하세요.",
            ));
        }
        let body = crate::chat::read_send_body(&mut io::stdin().lock())?;
        let mut serial = open_port(port)?;
        serial.clear(serialport::ClearBuffer::Input)?;
        return crate::chat::send(&mut *serial, &body, &mut io::stdout().lock());
    }

    if mode == TelegramMode::Pipeline {
        // Dashboard passes a complete bounded JSON document via a pipe.
        // Do not infer consent for interactive or arbitrary messages from it.
        if io::stdin().is_terminal() {
            return Err(io::Error::other(
                "파이프라인 알림 입력은 대시보드에서 전달하세요.",
            ));
        }
        let body = crate::pipeline::read_body(&mut io::stdin().lock())?;
        let mut serial = open_port(port)?;
        serial.clear(serialport::ClearBuffer::Input)?;
        return crate::pipeline::deliver(&mut *serial, &body, &mut io::stdout().lock());
    }

    if matches!(mode, TelegramMode::Send | TelegramMode::Test) {
        if !io::stdin().is_terminal() {
            return Err(io::Error::other("대화형 터미널에서 YES로 확인해야 합니다"));
        }
        let text = if mode == TelegramMode::Test {
            "PicoLink 연결 테스트".to_string()
        } else {
            print!("등록된 텔레그램으로 보낼 문장: ");
            io::stdout().flush()?;
            let mut line = Vec::new();
            use std::io::Read;
            io::stdin()
                .lock()
                .take((telegram::MAX_BODY + 2) as u64)
                .read_until(b'\n', &mut line)?;
            if !line.ends_with(b"\n") {
                return Err(io::Error::other("한 줄만 입력하세요 (최대 4096바이트)."));
            }
            String::from_utf8(line)
                .map_err(io::Error::other)?
                .trim_end_matches(['\r', '\n'])
                .into()
        };
        let id = format!(
            "m-{}-{}",
            std::process::id(),
            chrono::Utc::now()
                .timestamp_nanos_opt()
                .ok_or_else(|| io::Error::other("현재 시각을 확인하세요."))?
        );
        let body = telegram::send_body(&id, &text)?;
        println!(
            "등록된 텔레그램으로 보냅니다: {:?}",
            telegram::safe_console_text(&text)
        );
        print!("보내려면 YES: ");
        io::stdout().flush()?;
        let mut confirm = String::new();
        io::stdin().read_line(&mut confirm)?;
        if confirm.trim() != "YES" {
            println!("취소했습니다.");
            return Ok(());
        }
        let mut serial = open_port(port)?;
        serial.clear(serialport::ClearBuffer::Input)?;
        telegram::send(&mut *serial, &body).map_err(|error| {
            io::Error::other(format!(
                "{error} · Pi 접수 미확인 ({id}), 재전송 전에 Pi 웹에서 확인하세요."
            ))
        })?;
        println!(
            "Pi가 접수했습니다 (QUEUED, {id}). 텔레그램 발송 완료 여부는 Pi 웹에서 확인하세요."
        );
        return Ok(());
    }

    let pico_root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("LOCALAPPDATA 폴더를 확인할 수 없습니다."))?
        .join("PicoLink");
    let store = telegram::Store::new(&pico_root.join("telegram"), port);
    match mode {
        TelegramMode::Status => {
            let status = store.switch()?;
            println!(
                "{port} PC 명령 수신: {} (로컬 설정; Pi 중계 상태와 별개)",
                if status.enabled { "ON" } else { "OFF" }
            );
        }
        TelegramMode::On | TelegramMode::Off => {
            let enabled = mode == TelegramMode::On;
            store.set_enabled(enabled)?;
            println!(
                "{port} PC 명령 수신: {}",
                if enabled {
                    "ON (수신하려면 telegram-watch 실행)"
                } else {
                    "OFF"
                }
            );
        }
        TelegramMode::Watch | TelegramMode::Poll => {
            let watch = mode == TelegramMode::Watch;
            if watch {
                println!("{port} 텔레그램 폴링 (Ctrl+C 종료; 로컬 OFF 시 자동 종료)");
            }
            let mut delay = POLL_INTERVAL;
            let mut prev_problem = None;
            loop {
                let switch = store.switch()?;
                if !switch.enabled {
                    println!("{port} PC 명령 수신이 OFF입니다.");
                    break;
                }
                let result = (|| -> io::Result<()> {
                    // Release the exclusive Windows COM handle before sleeping, so
                    // file and AI operations still have an opportunity to open it.
                    let mut serial = open_port(port)?;
                    serial.clear(serialport::ClearBuffer::Input)?;
                    match telegram::poll(&mut *serial)? {
                        telegram::Poll::Empty => {
                            if !watch {
                                println!("대기 명령 없음.");
                            }
                        }
                        telegram::Poll::Off => {
                            if !watch {
                                println!("Pi 텔레그램 중계가 OFF입니다.");
                            }
                        }
                        telegram::Poll::Command(pending) => {
                            let ack = store.process(switch, &pending, |operation| {
                                if let telegram::Operation::Signal(kind) = operation {
                                    let result =
                                        crate::signal::store(&pico_root, &pending.id, kind);
                                    if let Err(error) = &result {
                                        eprintln!("작업 신호 접수 실패: {error}");
                                    }
                                    return result;
                                }
                                let mut output = io::stdout().lock();
                                match operation {
                                    telegram::Operation::Notify(text) => {
                                        writeln!(output, "[텔레그램 알림] {text}")
                                    }
                                    telegram::Operation::Status => writeln!(
                                        output,
                                        "[텔레그램] PicoLink가 상태 확인에 응답했습니다."
                                    ),
                                    telegram::Operation::Signal(_)
                                    | telegram::Operation::Reject => unreachable!(),
                                }?;
                                output.flush()
                            })?;
                            let Some(ack) = ack else {
                                // A local OFF or OFF→ON landed after POLL. This
                                // already-in-flight command must not run later.
                                telegram::ack(&mut *serial, &pending.id, telegram::Ack::Rejected)?;
                                return Ok(());
                            };
                            telegram::ack(&mut *serial, &pending.id, ack)?;
                        }
                    }
                    Ok(())
                })();
                if !watch {
                    return result;
                }
                match result {
                    Ok(()) => {
                        delay = POLL_INTERVAL;
                        prev_problem = None;
                    }
                    Err(error) => {
                        let problem = error.to_string();
                        if prev_problem.as_ref() != Some(&problem) {
                            eprintln!("{port} 확인 지연: {problem}");
                        }
                        prev_problem = Some(problem);
                        delay = (delay * 2).min(MAX_BACKOFF);
                    }
                }
                std::thread::sleep(delay);
            }
        }
        TelegramMode::Send
        | TelegramMode::Test
        | TelegramMode::Pipeline
        | TelegramMode::History
        | TelegramMode::ChatSend => unreachable!(),
    }
    Ok(())
}
