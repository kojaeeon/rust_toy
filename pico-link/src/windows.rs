use crate::{protocol, Command};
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
            let mut connection = match serialport::new(&port, BAUD)
                .data_bits(serialport::DataBits::Eight)
                .parity(serialport::Parity::None)
                .stop_bits(serialport::StopBits::One)
                .flow_control(serialport::FlowControl::None)
                // CircuitPython CDC uses DTR to report that a host is connected.
                .dtr_on_open(true)
                .timeout(Duration::from_millis(100))
                .open()
            {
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
        Command::Help => unreachable!(),
    }
}
