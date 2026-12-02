//! 트레이를 시작하지 않는 일회성 CLI. EXE 인수는 셸 문자열로 합치지 않는다.
use crate::notification::{self, Notification};
use std::ffi::OsString;
use std::io::Read;
use std::path::PathBuf;

pub const USAGE: &str = "Usage:\n  hotkeys.exe run notify --title <title> --msg <text>\n  hotkeys.exe run url --url <http(s)://host/path>\n  hotkeys.exe run exe --path <program.exe> [-- <arguments>...]\n  hotkeys.exe notify --title <title> --message <text>";

#[derive(Debug, PartialEq, Eq)]
pub enum Invocation {
    Tray,
    Notify(Notification),
    Url(String),
    Exe { path: PathBuf, args: Vec<OsString> },
    // 내부용: 부모 CLI가 생성한 별도 프로세스에서만 HTTP 처리를 한다.
    UrlWorker(String),
}

pub fn parse(args: impl IntoIterator<Item = OsString>, stdin: impl Read) -> Result<Invocation, String> {
    let mut args = args.into_iter();
    let Some(command) = args.next() else { return Ok(Invocation::Tray) };
    if command == "notify" {
        return notification::parse(args, stdin).map(Invocation::Notify);
    }
    if command == "--url-worker" {
        let url = one_url(&mut args)?;
        return Ok(Invocation::UrlWorker(url));
    }
    if command != "run" { return Err(USAGE.into()); }
    match args.next().as_deref().and_then(|s| s.to_str()) {
        Some("notify") => notification::parse(args, stdin).map(Invocation::Notify),
        Some("url") => {
            if args.next().as_deref() != Some(std::ffi::OsStr::new("--url")) { return Err(USAGE.into()); }
            one_url(&mut args).map(Invocation::Url)
        }
        Some("exe") => {
            if args.next().as_deref() != Some(std::ffi::OsStr::new("--path")) { return Err(USAGE.into()); }
            let path = args.next().filter(|s| !s.is_empty()).ok_or(USAGE)?;
            if path.to_string_lossy().contains('\0') { return Err("Invalid EXE path".into()); }
            let rest = match args.next() {
                None => Vec::new(),
                Some(separator) if separator == "--" => args.collect(),
                _ => return Err(USAGE.into()),
            };
            Ok(Invocation::Exe { path: path.into(), args: rest })
        }
        _ => Err(USAGE.into()),
    }
}

fn one_url(args: &mut impl Iterator<Item = OsString>) -> Result<String, String> {
    let url = args.next().and_then(|s| s.into_string().ok()).ok_or(USAGE)?;
    if args.next().is_some() { return Err(USAGE.into()); }
    web_url(&url)?;
    Ok(url)
}

#[derive(Debug, PartialEq, Eq)]
pub struct WebUrl {
    pub host: String,
    pub port: u16,
    pub secure: bool,
    pub resource: String,
}

/// WinHTTP에 전달할 호스트·포트·요청 대상을 분리한다. fragment는 HTTP로 보내지 않는다.
pub fn web_url(url: &str) -> Result<WebUrl, String> {
    let invalid = || "An absolute HTTP/HTTPS URL with a valid host and port is required".to_owned();
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) || url.contains('\\') {
        return Err(invalid());
    }
    let (scheme, rest) = url.split_once("://").ok_or_else(invalid)?;
    let secure = if scheme.eq_ignore_ascii_case("https") { true }
        else if scheme.eq_ignore_ascii_case("http") { false }
        else { return Err(invalid()) };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.is_empty() || authority.contains('@') { return Err(invalid()); }
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (host, suffix) = v6.split_once(']').ok_or_else(invalid)?;
        host.parse::<std::net::Ipv6Addr>().map_err(|_| invalid())?;
        (host, if suffix.is_empty() { None } else { Some(suffix.strip_prefix(':').ok_or_else(invalid)?) })
    } else {
        let (host, port) = authority.split_once(':').map_or((authority, None), |(h,p)| (h,Some(p)));
        if host.is_empty() || host.contains(['[', ']']) { return Err(invalid()); }
        (host, port)
    };
    let port = match port {
        Some(p) => p.parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(invalid)?,
        None => if secure { 443 } else { 80 },
    };
    let path = rest[end..].split('#').next().unwrap_or("");
    let resource = if path.starts_with('/') { path.to_owned() } else { format!("/{path}") };
    Ok(WebUrl { host: host.into(), port, secure, resource })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn call(args: &[&str]) -> Result<Invocation, String> { parse(args.iter().map(OsString::from), &[][..]) }
    #[test]
    fn preserves_notification_compatibility_and_korean_alias() {
        let expected = Invocation::Notify(Notification { title: "배포".into(), message: "정상 완료".into() });
        assert_eq!(call(&["run", "notify", "--title", "배포", "--msg", "정상 완료"]).unwrap(), expected);
        assert_eq!(call(&["notify", "--title", "배포", "--message", "정상 완료"]).unwrap(), expected);
        assert_eq!(call(&[]).unwrap(), Invocation::Tray);
    }
    #[test]
    fn keeps_exe_arguments_literal() {
        assert_eq!(call(&["run", "exe", "--path", "C:\\도구 폴더\\tool.exe", "--", "--config", "a b.toml", "&echo", ""]).unwrap(),
            Invocation::Exe { path: "C:\\도구 폴더\\tool.exe".into(), args: ["--config", "a b.toml", "&echo", ""].map(OsString::from).to_vec() });
    }
    #[test]
    fn accepts_queries_ipv6_and_https() {
        let u = web_url("http://[::1]:8080?x=a%20b&y=2#ignored").unwrap();
        assert_eq!((u.host.as_str(), u.port, u.resource.as_str()), ("::1",8080,"/?x=a%20b&y=2"));
        assert!(web_url("https://example.com/a").unwrap().secure);
        assert_eq!(call(&["run", "url", "--url", "http://localhost/health"]).unwrap(), Invocation::Url("http://localhost/health".into()));
    }
    #[test]
    fn rejects_missing_extra_and_invalid_arguments() {
        for args in [vec!["run"], vec!["run","exe","--path"], vec!["run","exe","--path",""], vec!["run","exe","--path","a.exe","--bad"], vec!["run","url","--url"], vec!["run","url","--url","http://a","--timeout","60"]] {
            assert!(call(&args).is_err(), "{args:?}");
        }
        for url in ["ftp://host/a", "http://", "http://a:0", "http://a:99999", "http://a:x", "http://user:pass@a/", "http://a/\r\nx", "http://a\\b/", "http://[bad]/"] {
            assert!(web_url(url).is_err(), "{url}");
        }
    }
}
