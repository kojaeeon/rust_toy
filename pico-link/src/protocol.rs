use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

// PL3 PUT and PL4 ASK match the current Pico firmware and Pi peer.
// Keep individual Windows serial writes small; ACK only at wire block boundaries.
pub(crate) const UPLOAD_BLOCK: usize = 64 * 1024;
const SERIAL_WRITE_CHUNK: usize = 4 * 1024;

pub(crate) fn write_upload_block(port: &mut (impl Write + ?Sized), block: &[u8]) -> io::Result<()> {
    for chunk in block.chunks(SERIAL_WRITE_CHUNK) {
        port.write_all(chunk)?;
    }
    Ok(())
}

const REQUEST: &[u8] = b"PING\n";
const MAX_REPLY: usize = 32;

#[derive(Debug)]
pub(crate) enum PingError {
    Send(io::Error),
    Read(io::Error),
    NoResponse,
    InvalidResponse,
}

impl std::fmt::Display for PingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Send(e) => write!(f, "SEND_FAILED: {e}"),
            Self::Read(e) => write!(f, "READ_FAILED: {e}"),
            Self::NoResponse => {
                f.write_str("NO_PONG: timed out or the device closed the connection")
            }
            Self::InvalidResponse => {
                f.write_str("INVALID_RESPONSE: expected a line containing only PONG")
            }
        }
    }
}

pub(crate) fn ping(
    port: &mut (impl Read + Write + ?Sized),
    timeout: Duration,
) -> Result<(), PingError> {
    port.write_all(REQUEST).map_err(PingError::Send)?;
    let started = Instant::now();
    let mut line = [0_u8; MAX_REPLY];
    let mut len = 0;
    let mut byte = [0];
    loop {
        if started.elapsed() >= timeout {
            return Err(PingError::NoResponse);
        }
        match port.read(&mut byte) {
            Ok(0) => return Err(PingError::NoResponse),
            Ok(_) if byte[0] == b'\n' => {
                let value = &line[..len];
                let value = value.strip_suffix(b"\r").unwrap_or(value);
                return if value == b"PONG" {
                    Ok(())
                } else {
                    Err(PingError::InvalidResponse)
                };
            }
            Ok(_) if len == line.len() => return Err(PingError::InvalidResponse),
            Ok(_) => {
                line[len] = byte[0];
                len += 1;
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                ) =>
            {
                continue
            }
            Err(e) => return Err(PingError::Read(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        input: io::Cursor<Vec<u8>>,
        output: Vec<u8>,
        read_error: Option<io::ErrorKind>,
        write_error: Option<io::ErrorKind>,
    }

    fn fake(input: &[u8]) -> Fake {
        Fake {
            input: io::Cursor::new(input.into()),
            output: vec![],
            read_error: None,
            write_error: None,
        }
    }

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match self.read_error {
                Some(kind) => Err(kind.into()),
                None => self.input.read(buf),
            }
        }
    }

    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            match self.write_error {
                Some(kind) => Err(kind.into()),
                None => self.output.write(buf),
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn round_trip_is_single_ping_and_accepts_lf_or_crlf() {
        for bytes in [b"PONG\n".as_slice(), b"PONG\r\n".as_slice()] {
            let mut stub = fake(bytes);
            assert!(ping(&mut stub, Duration::from_millis(100)).is_ok());
            assert_eq!(stub.output, b"PING\n");
        }
    }

    #[test]
    fn rejects_wrong_reply_and_excessive_reply() {
        let oversized = [b'x'; MAX_REPLY + 1];
        for bytes in [
            b"PING\n".as_slice(),
            b"PONG EXTRA\n".as_slice(),
            oversized.as_slice(),
        ] {
            let mut stub = fake(bytes);
            assert!(matches!(
                ping(&mut stub, Duration::from_millis(100)),
                Err(PingError::InvalidResponse)
            ));
        }
    }

    #[test]
    fn times_out_without_retrying_request_and_rejects_partial_pong() {
        let mut stub = fake(b"");
        stub.read_error = Some(io::ErrorKind::TimedOut);
        assert!(matches!(
            ping(&mut stub, Duration::from_millis(5)),
            Err(PingError::NoResponse)
        ));
        assert_eq!(stub.output, REQUEST);
        let mut stub = fake(b"PONG");
        assert!(matches!(
            ping(&mut stub, Duration::from_millis(100)),
            Err(PingError::NoResponse)
        ));
    }

    #[test]
    fn distinguishes_write_and_read_errors() {
        let mut stub = fake(b"PONG\n");
        stub.write_error = Some(io::ErrorKind::BrokenPipe);
        let send = ping(&mut stub, Duration::from_millis(100)).unwrap_err();
        assert!(send.to_string().starts_with("SEND_FAILED:"));
        stub.write_error = None;
        stub.read_error = Some(io::ErrorKind::NotConnected);
        let read = ping(&mut stub, Duration::from_millis(100)).unwrap_err();
        assert!(read.to_string().starts_with("READ_FAILED:"));
    }
}
