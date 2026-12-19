use std::{env, process::ExitCode};

#[cfg(any(windows, test))]
mod ai;
#[cfg(any(windows, test))]
mod chat;
#[cfg(any(windows, test))]
mod outbox;
#[cfg(any(windows, test))]
mod pipeline;
#[cfg(any(windows, test))]
mod protocol;
#[cfg(any(windows, test))]
mod signal;
#[cfg(any(windows, test))]
mod telegram;
#[cfg(windows)]
mod windows;

const VERSION_LINE: &str = concat!("pico-link ", env!("CARGO_PKG_VERSION"));
const HELP: &str = concat!("pico-link ", env!("CARGO_PKG_VERSION"), " (Windows Pico outbox)\n\nUSAGE:\n  pico-link list\n  pico-link ping --port COM3\n  pico-link files --port COM4\n  pico-link receive --port COM4 --id <file ID>\n  pico-link send --port COM4 --file <file>\n  pico-link ai-check|ai-models|ai-ask|ai-ask-context --port COM4\n  pico-link telegram-status|telegram-on|telegram-off --port COM4\n  pico-link telegram-watch|telegram-poll --port COM4\n  pico-link telegram-send|telegram-test --port COM4\n  pico-link telegram-pipeline --port COM4  (JSON on stdin)\n  pico-link telegram-history --port COM4\n  pico-link telegram-chat-send --port COM4  (JSON on stdin)\n  pico-link --version\n  pico-link --help");

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Help,
    Version,
    List,
    Ping(String),
    Ai { mode: String, port: String },
    Telegram { mode: TelegramMode, port: String },
    Files(String),
    Receive { port: String, id: String },
    Send { port: String, file: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TelegramMode {
    Status,
    On,
    Off,
    Watch,
    Poll,
    Send,
    Test,
    Pipeline,
    History,
    ChatSend,
}

fn telegram_mode(mode: &str) -> Option<TelegramMode> {
    Some(match mode {
        "telegram-status" => TelegramMode::Status,
        "telegram-on" => TelegramMode::On,
        "telegram-off" => TelegramMode::Off,
        "telegram-watch" => TelegramMode::Watch,
        "telegram-poll" => TelegramMode::Poll,
        "telegram-send" => TelegramMode::Send,
        "telegram-test" => TelegramMode::Test,
        "telegram-pipeline" => TelegramMode::Pipeline,
        "telegram-history" => TelegramMode::History,
        "telegram-chat-send" => TelegramMode::ChatSend,
        _ => return None,
    })
}

fn parse(args: &[String]) -> Result<Command, &'static str> {
    match args {
        [] => Ok(Command::Help),
        [flag] if flag == "--help" || flag == "-h" => Ok(Command::Help),
        [flag] if flag == "--version" || flag == "-V" => Ok(Command::Version),
        [mode] if mode == "list" => Ok(Command::List),
        [mode, flag, port] if flag == "--port" && mode.starts_with("telegram-") => {
            Ok(Command::Telegram {
                mode: telegram_mode(mode).ok_or("Unknown Telegram command")?,
                port: parse_port(port)?,
            })
        }

        [mode, flag, port]
            if matches!(
                mode.as_str(),
                "ai-check" | "ai-models" | "ai-ask" | "ai-ask-context"
            ) && flag == "--port" =>
        {
            Ok(Command::Ai {
                mode: mode.clone(),
                port: parse_port(port)?,
            })
        }
        [mode, flag, port] if mode == "ping" && flag == "--port" => {
            parse_port(port).map(Command::Ping)
        }
        [mode, flag, port] if mode == "files" && flag == "--port" => {
            parse_port(port).map(Command::Files)
        }
        [mode, flag, port, id_flag, id]
            if mode == "receive" && flag == "--port" && id_flag == "--id" =>
        {
            let id = id.to_ascii_uppercase();
            if !valid_id(&id) {
                return Err("Use the file ID shown by the files command");
            }
            Ok(Command::Receive {
                port: parse_port(port)?,
                id,
            })
        }
        [mode, flag, port, file_flag, file]
            if mode == "send" && flag == "--port" && file_flag == "--file" && !file.is_empty() =>
        {
            Ok(Command::Send {
                port: parse_port(port)?,
                file: file.clone(),
            })
        }
        _ => Err("Invalid arguments"),
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 13
        && id.starts_with('F')
        && id.as_bytes()[1..]
            .iter()
            .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(b))
}

fn parse_port(port: &str) -> Result<String, &'static str> {
    let name = port.to_ascii_uppercase();
    let suffix = name
        .strip_prefix("COM")
        .ok_or("Expected a COM port such as COM3")?;
    if !suffix.is_empty()
        && !suffix.starts_with('0')
        && suffix.bytes().all(|b| b.is_ascii_digit())
        && suffix.parse::<u32>().is_ok()
    {
        Ok(name)
    } else {
        Err("Expected a COM port such as COM3")
    }
}

fn main() -> ExitCode {
    let args: Result<Vec<_>, _> = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect();
    let Ok(args) = args else {
        eprintln!("Invalid arguments: use a COM port such as COM3.");
        return ExitCode::from(2);
    };
    match parse(&args) {
        Ok(Command::Help) => {
            println!("{HELP}");
            ExitCode::SUCCESS
        }
        Ok(Command::Version) => {
            println!("{VERSION_LINE}");
            ExitCode::SUCCESS
        }
        Ok(command) => run(command),
        Err(error) => {
            eprintln!("{error}\n\n{HELP}");
            ExitCode::from(2)
        }
    }
}

#[cfg(windows)]
fn run(command: Command) -> ExitCode {
    ExitCode::from(windows::run(command))
}

#[cfg(not(windows))]
fn run(_command: Command) -> ExitCode {
    eprintln!("UNSUPPORTED: this tool requires Windows.");
    ExitCode::from(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn help_and_version_use_the_package_version() {
        assert_eq!(parse(&[]), Ok(Command::Help));
        assert_eq!(parse(&args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse(&args(&["--version"])), Ok(Command::Version));
        assert_eq!(parse(&args(&["-V"])), Ok(Command::Version));
        assert!(HELP.lines().next().unwrap().starts_with(VERSION_LINE));
        assert!(HELP.contains("pico-link --version"));
    }

    #[test]
    fn accepts_list_and_normalizes_port() {
        assert_eq!(parse(&args(&["list"])), Ok(Command::List));
        assert_eq!(
            parse(&args(&["ping", "--port", "com12"])),
            Ok(Command::Ping("COM12".into()))
        );
    }

    #[test]
    fn accepts_explicit_file_id_and_rejects_paths_and_old_hash_argument() {
        assert_eq!(
            parse(&args(&["files", "--port", "com4"])),
            Ok(Command::Files("COM4".into()))
        );
        assert_eq!(
            parse(&args(&[
                "receive",
                "--port",
                "COM4",
                "--id",
                "f0123456789ab"
            ])),
            Ok(Command::Receive {
                port: "COM4".into(),
                id: "F0123456789AB".into()
            })
        );
        assert!(parse(&args(&["receive", "--port", "COM4", "--id", "../private"])).is_err());
        assert!(parse(&args(&[
            "receive", "--port", "COM4", "--sha256", "anything"
        ]))
        .is_err());
    }

    #[test]
    fn telegram_commands_require_explicit_com_and_take_no_content_on_command_line() {
        assert_eq!(
            parse(&args(&["telegram-watch", "--port", "com4"])),
            Ok(Command::Telegram {
                mode: TelegramMode::Watch,
                port: "COM4".into()
            })
        );
        assert_eq!(
            parse(&args(&["telegram-pipeline", "--port", "com4"])),
            Ok(Command::Telegram {
                mode: TelegramMode::Pipeline,
                port: "COM4".into()
            })
        );
        assert!(parse(&args(&["telegram-pipeline", "--port", "COM4", "payload"])).is_err());
        assert_eq!(
            parse(&args(&["telegram-history", "--port", "com4"])),
            Ok(Command::Telegram {
                mode: TelegramMode::History,
                port: "COM4".into()
            })
        );
        assert_eq!(
            parse(&args(&["telegram-chat-send", "--port", "com4"])),
            Ok(Command::Telegram {
                mode: TelegramMode::ChatSend,
                port: "COM4".into()
            })
        );
        assert!(parse(&args(&["telegram-chat-send", "--port", "COM4", "payload"])).is_err());
        assert!(parse(&args(&["telegram-on"])).is_err());
        assert!(parse(&args(&["telegram-run", "--port", "COM4"])).is_err());
        assert!(parse(&args(&["telegram-send", "--port", "COM4", "secret"])).is_err());
    }

    #[test]
    fn rejects_implicit_targets_and_invalid_port_names() {
        for port in ["COM0", "COM03", "LPT3", "COM3:", "COM+3", " COM3"] {
            assert!(parse(&args(&["ping", "--port", port])).is_err());
        }
        assert!(parse(&args(&["ping"])).is_err());
        assert!(parse(&args(&["list", "COM3"])).is_err());
    }
}
