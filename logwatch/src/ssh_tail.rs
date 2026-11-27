//! SSH transports raw tail output. The viewer decodes it with the local line decoder.

use std::{
    io::{self, Read},
    net::{TcpStream, ToSocketAddrs},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use ssh2::{CheckResult, KnownHostFileKind, Session};

use crate::{
    config::SshProfile,
    tail::{Batch, LineDecoder},
};

const IO_WAIT: Duration = Duration::from_millis(25);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const QUEUE_CAPACITY: usize = 16;

enum Message {
    Opened,
    Data(Vec<u8>),
    Notice(String),
    Boundary(String),
    Finished,
    Failed(String),
}

struct Worker {
    messages: Receiver<Message>,
    stopped: Arc<AtomicBool>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

pub struct SshTail {
    profile: Arc<SshProfile>,
    worker: Worker,
    decoder: LineDecoder,
    lines: usize,
    pub(crate) generation: u64,
    pub(crate) status: String,
}

impl SshTail {
    pub fn new(mut profile: SshProfile, default_lines: usize, follow: bool) -> Result<Self> {
        let lines = profile.initial_lines.unwrap_or(default_lines);
        if lines == 0
            || profile.port == 0
            || profile.host.trim().is_empty()
            || profile.user.trim().is_empty()
        {
            bail!("SSH host, user, nonzero port and positive initial_lines are required");
        }
        if !profile.path.starts_with('/') || profile.path.contains(['\0', '\r', '\n']) {
            bail!("SSH log path must be an absolute Linux path on one line");
        }
        let decoder = LineDecoder::new(&profile.encoding)?;
        if profile.known_hosts.is_none() {
            profile.known_hosts = Some(default_known_hosts()?);
        }
        if profile.password.as_deref().is_none_or(str::is_empty) {
            profile.password = Some(
                rpassword::prompt_password(format!(
                    "{}@{} SSH password: ",
                    profile.user, profile.host
                ))
                .context("Read SSH password; configure password when stdin is unattended")?,
            );
        }
        let profile = Arc::new(profile);
        let worker = start_worker(Arc::clone(&profile), lines, follow)?;
        Ok(Self {
            profile,
            worker,
            decoder,
            lines,
            generation: 1,
            status: "SSH connecting…".into(),
        })
    }

    pub(crate) fn poll(&mut self) -> Vec<(u64, Batch)> {
        let mut batches = Vec::new();
        for _ in 0..QUEUE_CAPACITY {
            let Ok(message) = self.worker.messages.try_recv() else {
                break;
            };
            let batch = match message {
                Message::Opened => {
                    self.status = "SSH connected".into();
                    continue;
                }
                Message::Data(bytes) => Batch {
                    lines: self.decoder.consume(&bytes),
                    reset: false,
                },
                Message::Notice(message) => {
                    self.status = format!("SSH tail: {message}");
                    continue;
                }
                Message::Boundary(message) => {
                    self.generation += 1;
                    self.decoder.next_generation();
                    self.status = format!("SSH tail: {message}");
                    Batch {
                        lines: vec![],
                        reset: true,
                    }
                }
                Message::Finished => {
                    self.status = "SSH disconnected · R to reconnect".into();
                    continue;
                }
                Message::Failed(error) => {
                    self.status = format!("SSH: {error} · R to reconnect");
                    continue;
                }
            };
            batches.push((self.generation, batch));
        }
        batches
    }

    pub(crate) fn clear_partial(&mut self) {
        // Drain already buffered messages without passing their lines to the parser.
        let _ = self.poll();
        self.decoder.clear_partial();
    }

    pub(crate) fn reconnect(&mut self) -> Result<()> {
        let worker = start_worker(Arc::clone(&self.profile), self.lines, true)?;
        self.worker = worker;
        self.generation += 1;
        self.decoder.next_generation();
        self.status = "SSH reconnecting…".into();
        Ok(())
    }

    pub(crate) fn counters(&self) -> (u64, u64, u64) {
        (
            self.generation,
            self.decoder.replacements,
            self.decoder.oversized_lines,
        )
    }

    pub fn dump(mut self, mut line: impl FnMut(u64, &str)) -> Result<()> {
        let mut notice: Option<String> = None;
        while let Ok(message) = self.worker.messages.recv() {
            match message {
                Message::Data(bytes) => {
                    for (number, text) in self.decoder.consume(&bytes) {
                        line(number, &text);
                    }
                }
                Message::Finished => {
                    for (number, text) in self.decoder.finish() {
                        line(number, &text);
                    }
                    return Ok(());
                }
                Message::Failed(error) => match notice {
                    Some(notice) if !error.contains(&notice) => bail!("{error}: {notice}"),
                    _ => bail!("{error}"),
                },
                Message::Notice(text) | Message::Boundary(text) => notice = Some(text),
                Message::Opened => {}
            }
        }
        bail!("SSH worker stopped before reporting an exit status");
    }
}

fn default_known_hosts() -> Result<PathBuf> {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let dir = std::env::var_os(home).context("Set known_hosts or configure a home directory")?;
    Ok(PathBuf::from(dir).join(".ssh").join("known_hosts"))
}

fn start_worker(profile: Arc<SshProfile>, lines: usize, follow: bool) -> Result<Worker> {
    let (sender, messages) = mpsc::sync_channel(QUEUE_CAPACITY);
    let stopped = Arc::new(AtomicBool::new(false));
    let cancel = Arc::clone(&stopped);
    thread::Builder::new()
        .name("logwatch-ssh".into())
        .spawn(move || {
            let result = stream(&profile, lines, follow, &sender, &cancel);
            let end = match result {
                Ok(()) => Message::Finished,
                Err(error) => Message::Failed(format!("{error:#}")),
            };
            send(&sender, &cancel, end);
        })
        .context("Start SSH reader")?;
    Ok(Worker { messages, stopped })
}

fn send(sender: &SyncSender<Message>, stopped: &AtomicBool, mut message: Message) -> bool {
    while !stopped.load(Ordering::Relaxed) {
        match sender.try_send(message) {
            Ok(()) => return true,
            Err(TrySendError::Full(pending)) => message = pending,
            Err(TrySendError::Disconnected(_)) => return false,
        }
        thread::sleep(IO_WAIT);
    }
    false
}

fn connect(profile: &SshProfile, stopped: &AtomicBool) -> Result<Session> {
    let addresses = (profile.host.as_str(), profile.port)
        .to_socket_addrs()
        .context("Resolve SSH host")?;
    let mut socket = None;
    let mut last_error = None;
    for address in addresses {
        if stopped.load(Ordering::Relaxed) {
            bail!("SSH connection cancelled");
        }
        match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            Ok(stream) => {
                socket = Some(stream);
                break;
            }
            Err(error) => last_error = Some(error),
        }
    }
    let socket = match socket {
        Some(socket) => socket,
        None => bail!(
            "Connect to SSH host: {}",
            last_error.map_or_else(|| "no address found".into(), |error| error.to_string())
        ),
    };
    let mut session = Session::new()?;
    session.set_tcp_stream(socket);
    session.set_timeout(CONNECT_TIMEOUT.as_millis() as u32);
    session.handshake().context("SSH handshake")?;

    let known_path = profile
        .known_hosts
        .as_deref()
        .context("Missing known_hosts path")?;
    let mut known = session.known_hosts()?;
    known
        .read_file(known_path, KnownHostFileKind::OpenSSH)
        .with_context(|| {
            format!(
                "Read {}. Verify and enroll the SSH host using your SSH client",
                known_path.display()
            )
        })?;
    let (key, _) = session
        .host_key()
        .context("Server did not provide an SSH host key")?;
    match known.check_port(&profile.host, profile.port, key) {
        CheckResult::Match => {}
        CheckResult::Mismatch => {
            bail!("SSH host key changed for {}:{}", profile.host, profile.port)
        }
        _ => bail!(
            "SSH host key is not trusted for {}:{}; check {}",
            profile.host,
            profile.port,
            known_path.display()
        ),
    }
    session
        .userauth_password(
            &profile.user,
            profile.password.as_deref().unwrap_or_default(),
        )
        .context("SSH password authentication failed")?;
    Ok(session)
}

fn remote_command(path: &str, lines: usize, follow: bool) -> String {
    let quoted_path = path.replace('\'', "'\\''");
    let mode = if follow { " -F" } else { "" };
    format!("LC_ALL=C tail -n {lines}{mode} -- '{quoted_path}'")
}

fn stream(
    profile: &SshProfile,
    lines: usize,
    follow: bool,
    sender: &SyncSender<Message>,
    stopped: &AtomicBool,
) -> Result<()> {
    let session = connect(profile, stopped)?;
    let mut channel = session.channel_session().context("Open SSH channel")?;
    channel
        .exec(&remote_command(&profile.path, lines, follow))
        .context("Start remote tail")?;
    if !send(sender, stopped, Message::Opened) {
        return Ok(());
    }
    session.set_blocking(false);
    let mut stderr = channel.stderr();
    let mut notice_decoder = LineDecoder::new("utf-8")?;
    let mut data = [0; 16 * 1024];
    let mut notices = [0; 2048];
    let mut last_notice = None;

    while !stopped.load(Ordering::Relaxed) {
        let notice_count = read_available(&mut stderr, &mut notices)?;
        for (_, notice) in notice_decoder.consume(&notices[..notice_count]) {
            last_notice = Some(notice.clone());
            let message = if notice.ends_with("file truncated")
                || (notice.contains("has been replaced;") && notice.ends_with("following new file"))
                || notice.ends_with("has appeared;  following new file")
                || notice.ends_with("has appeared; following new file")
            {
                Message::Boundary(notice)
            } else {
                Message::Notice(notice)
            };
            if !send(sender, stopped, message) {
                return Ok(());
            }
        }
        let count = read_available(&mut channel, &mut data)?;
        if count > 0 && !send(sender, stopped, Message::Data(data[..count].to_vec())) {
            return Ok(());
        }
        if count == 0 && notice_count == 0 {
            if channel.eof() {
                session.set_blocking(true);
                channel.wait_close().context("Wait for remote tail exit")?;
                let status = channel.exit_status()?;
                if status != 0 {
                    let detail = last_notice.unwrap_or_default();
                    bail!("Remote tail exited with status {status} {detail}");
                }
                return Ok(());
            }
            thread::sleep(IO_WAIT);
        }
    }
    Ok(())
}

fn read_available(reader: &mut impl Read, buffer: &mut [u8]) -> Result<usize> {
    match reader.read(buffer) {
        Ok(count) => Ok(count),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(0),
        Err(error) => Err(error).context("Read SSH stream"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_quotes_paths_for_the_remote_shell() {
        assert_eq!(
            remote_command("/var/log/it's $(literal).log", 12, true),
            "LC_ALL=C tail -n 12 -F -- '/var/log/it'\\''s $(literal).log'"
        );
        assert_eq!(
            remote_command("/tmp/example.log", 7, false),
            "LC_ALL=C tail -n 7 -- '/tmp/example.log'"
        );
    }
}
