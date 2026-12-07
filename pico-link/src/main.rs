use std::{env, process::ExitCode};

#[cfg(any(windows, test))]
mod protocol;
#[cfg(any(windows, test))]
mod transfer;
#[cfg(windows)]
mod windows;

const HELP: &str = "pico-link (Windows USB serial diagnostic)\n\nUSAGE:\n  pico-link list\n  pico-link ping --port COM3\n  pico-link receive --port COM4 --sha256 <64 hex digits>\n  pico-link --help";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Help,
    List,
    Ping(String),
    Receive { port: String, sha: String },
}

fn parse(args: &[String]) -> Result<Command, &'static str> {
    match args {
        [] => Ok(Command::Help),
        [flag] if flag == "--help" || flag == "-h" => Ok(Command::Help),
        [mode] if mode == "list" => Ok(Command::List),
        [mode, flag, port] if mode == "ping" && flag == "--port" => {
            parse_port(port).map(Command::Ping)
        }
        [mode, flag, port, hash_flag, sha]
            if mode == "receive" && flag == "--port" && hash_flag == "--sha256" =>
        {
            if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(
                    "Use the expected SHA-256 from the approved original file (64 hex digits)",
                );
            }
            Ok(Command::Receive {
                port: parse_port(port)?,
                sha: sha.to_ascii_lowercase(),
            })
        }
        _ => Err("Invalid arguments"),
    }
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
    fn accepts_list_and_normalizes_port() {
        assert_eq!(parse(&args(&["list"])), Ok(Command::List));
        assert_eq!(
            parse(&args(&["ping", "--port", "com12"])),
            Ok(Command::Ping("COM12".into()))
        );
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
