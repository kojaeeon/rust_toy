use crate::{outbox, protocol, Command};
use chrono::Local;
use std::io::{self, IsTerminal, Write};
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
        Command::Files(port) => outbox_command(&port, None),
        Command::Receive { port, id } => outbox_command(&port, Some(&id)),
        Command::Help => unreachable!(),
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
