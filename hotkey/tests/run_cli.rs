#![cfg(windows)]
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn hotkeys() -> Command { Command::new(env!("CARGO_BIN_EXE_hotkeys")) }

#[test]
fn url_returns_before_the_response_and_sends_a_get() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/health?test=1", listener.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut bytes = [0; 4096];
        let n = socket.read(&mut bytes).unwrap();
        tx.send(String::from_utf8_lossy(&bytes[..n]).into_owned()).unwrap();
        // 응답은 보내지 않아도 호출한 CLI는 이미 반환해야 한다.
        std::thread::sleep(Duration::from_secs(2));
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    });
    let start = Instant::now();
    let output = hotkeys().args(["run", "url", "--url", &url]).output().unwrap();
    assert!(output.status.success());
    assert!(start.elapsed() < Duration::from_secs(2), "URL CLI waited for network response");
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    let request = rx.recv_timeout(Duration::from_secs(6)).unwrap();
    assert!(request.starts_with("GET /health?test=1 HTTP/1.1\r\n"), "{request}");
}

#[test]
fn worker_exits_within_five_seconds_even_if_headers_never_arrive() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/stall", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        std::thread::sleep(Duration::from_secs(8));
        drop(socket);
    });
    let start = Instant::now();
    let mut child = hotkeys().args(["--url-worker", &url])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    loop {
        if let Some(status) = child.try_wait().unwrap() { assert!(status.success()); break; }
        if start.elapsed() > Duration::from_secs(7) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("HTTP worker exceeded its five-second lifetime");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    // OS 스케줄링 여유는 두되 단순 연결 실패로 즉시 끝난 경우와 구분한다.
    assert!(start.elapsed() >= Duration::from_secs(4));
}

#[test]
fn exe_launch_preserves_spaces_unicode_and_metacharacters() {
    let folder = std::env::temp_dir().join(format!("hotkeys-cli-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let script = folder.join("check args.ps1");
    let output = folder.join("args.txt");
    std::fs::write(&script, "param([string]$OutputFile, [string]$Value)\n[IO.File]::WriteAllText($OutputFile, $Value)\n").unwrap();
    let value = "한글 공백 & literal";
    let status = hotkeys().args(["run", "exe", "--path", "powershell.exe", "--", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script).arg(&output).arg(value).status().unwrap();
    assert!(status.success());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if std::fs::read_to_string(&output).ok().as_deref() == Some(value) { break; }
        assert!(Instant::now() < deadline, "EXE arguments were not delivered");
        std::thread::sleep(Duration::from_millis(50));
    }
    std::fs::remove_dir_all(folder).unwrap();
}
