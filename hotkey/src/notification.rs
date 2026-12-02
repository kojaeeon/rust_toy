use std::ffi::OsString;
use std::io::Read;

pub const USAGE: &str = "Usage: hotkeys.exe run notify [--title <title>] (--msg <text> | --stdin)\nLegacy: hotkeys.exe notify [--title <title>] (--message <text> | --stdin)";

#[derive(Debug, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub message: String,
}

pub fn parse(
    args: impl IntoIterator<Item = OsString>,
    mut stdin: impl Read,
) -> Result<Notification, String> {
    let mut title = None;
    let mut message = None;
    let mut from_stdin = false;
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--title") if title.is_none() => title = Some(read_value(&mut args, "--title")?),
            Some("--message" | "--msg") if message.is_none() && !from_stdin => {
                message = Some(read_value(&mut args, "--msg/--message")?);
            }
            Some("--stdin") if message.is_none() && !from_stdin => from_stdin = true,
            _ => return Err(USAGE.to_owned()),
        }
    }

    let title = title.unwrap_or_else(|| "Hotkeys".to_owned());
    validate_text(&title, "Notification title")?;

    let message = if from_stdin {
        let mut text = String::new();
        stdin
            .read_to_string(&mut text)
            .map_err(|error| format!("Cannot read UTF-8 notification from stdin: {error}"))?;
        if text.starts_with('\u{feff}') {
            text.remove(0);
        }
        text
    } else {
        message.ok_or_else(|| USAGE.to_owned())?
    };
    validate_text(&message, "Notification message")?;
    Ok(Notification { title, message })
}

fn read_value(args: &mut impl Iterator<Item = OsString>, option: &str) -> Result<String, String> {
    args.next()
        .and_then(|value| value.into_string().ok())
        .ok_or_else(|| format!("{option} requires a Unicode value.\n{USAGE}"))
}

fn validate_text(text: &str, label: &str) -> Result<(), String> {
    if text.trim().is_empty() || text.contains('\0') {
        return Err(format!("{label} must contain text without NUL characters."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_args(args: &[&str], stdin: &[u8]) -> Result<Notification, String> {
        parse(args.iter().map(OsString::from), stdin)
    }

    #[test]
    fn reads_unicode_title_and_message() {
        let notice =
            parse_args(&["--title", "배포 완료", "--message", "변경 파일 3개"], &[]).unwrap();
        assert_eq!(notice.title, "배포 완료");
        assert_eq!(notice.message, "변경 파일 3개");
    }

    #[test]
    fn reads_multiline_stdin_with_utf8_bom() {
        let notice = parse_args(&["--stdin"], "\u{feff}첫 줄\r\n둘째 줄".as_bytes()).unwrap();
        assert_eq!(notice.title, "Hotkeys");
        assert_eq!(notice.message, "첫 줄\r\n둘째 줄");
    }

    #[test]
    fn rejects_invalid_requests() {
        assert!(parse_args(&[], &[]).is_err());
        assert!(parse_args(&["--message"], &[]).is_err());
        assert!(parse_args(&["--message", "text", "--stdin"], b"stdin").is_err());
        assert!(parse_args(&["--stdin", "--message", "text"], b"stdin").is_err());
        assert!(parse_args(&["--message", "bad\0text"], &[]).is_err());
        assert!(parse_args(&["--stdin"], &[]).is_err());
        assert!(parse_args(&["--stdin"], &[0xff]).is_err());
    }
}
