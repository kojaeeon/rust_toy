use crate::{protocol, transfer, Command};
use std::io::{self, IsTerminal, Write};
use std::time::Duration;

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
        Command::Receive { port, sha } => receive(port, sha),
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

fn receive(port: String, sha: String) -> u8 {
    let mut connection = match open_port(&port) {
        Ok(connection) => connection,
        Err(e) => {
            eprintln!("OPEN_FAILED {port}: {e}");
            return 3;
        }
    };
    let result = (|| -> io::Result<()> {
        if !io::stdin().is_terminal() {
            return Err(io::Error::other(
                "receive requires confirmation in an interactive terminal",
            ));
        }
        connection.clear(serialport::ClearBuffer::Input)?;
        let info = transfer::transaction(&mut *connection, "FILE_META\n")?;
        let size = transfer::file_size(&info)?;
        let out = std::env::current_dir()?;
        let path = out.join(transfer::NAME);
        if path.try_exists()? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "output file already exists",
            ));
        }
        println!(
            "Port: {port}\nFile: {}\nBytes: {size}\nExpected SHA-256: {sha}\nDestination: {}",
            transfer::NAME,
            path.display()
        );
        print!("Receive this approved file? Type YES: ");
        io::stdout().flush()?;
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        if input.trim() != "YES" {
            return Err(io::Error::other("cancelled; nothing saved"));
        }
        let saved = transfer::receive_with(size, &sha, &out, |command| {
            transfer::transaction(&mut *connection, command)
        })?;
        println!("SAVED {}", saved.display());
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("RECEIVE_FAILED: {e}");
            4
        }
    }
}
