use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const NAME: &str = "pico-approved.bin";
const LIMIT: usize = 1024;
const CHUNK: usize = 16;
const FRAME: usize = 64;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn fields(value: &str) -> impl Iterator<Item = &str> {
    value.split(' ')
}

pub fn transaction(port: &mut (impl Read + Write + ?Sized), command: &str) -> io::Result<String> {
    port.write_all(command.as_bytes())?;
    let start = Instant::now();
    let mut result = Vec::new();
    let mut byte = [0; 1];
    while start.elapsed() < Duration::from_secs(2) {
        match port.read(&mut byte) {
            Ok(0) => continue,
            Ok(_) if byte[0] == b'\n' => {
                let result = result.strip_suffix(b"\r").unwrap_or(&result);
                if !result.iter().all(|b| (32..=126).contains(b)) {
                    return Err(invalid("invalid response characters"));
                }
                let line =
                    String::from_utf8(result.to_vec()).map_err(|_| invalid("invalid response"))?;
                if line.starts_with("FILE_ERR ") {
                    return Err(invalid(&line));
                }
                return Ok(line);
            }
            Ok(_) if result.len() < FRAME => result.push(byte[0]),
            Ok(_) => return Err(invalid("response is too long")),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                        | io::ErrorKind::WouldBlock
                ) =>
            {
                continue
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "no file response from Pico",
    ))
}

pub fn file_size(response: &str) -> io::Result<usize> {
    let mut f = fields(response);
    if f.next() != Some("FILE") || f.next() != Some(NAME) {
        return Err(invalid("unexpected file name or response"));
    }
    let size = f
        .next()
        .and_then(decimal)
        .filter(|n| (1..=LIMIT).contains(n));
    match (size, f.next()) {
        (Some(size), None) => Ok(size),
        _ => Err(invalid("expected one file from 1 to 1024 bytes")),
    }
}

fn decimal(s: &str) -> Option<usize> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

pub fn valid_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn data_chunk(line: &str, offset: usize, length: usize) -> io::Result<Vec<u8>> {
    let mut f = fields(line);
    if f.next() != Some("DATA") || f.next().and_then(decimal) != Some(offset) {
        return Err(invalid("response carries the wrong byte offset"));
    }
    let hex = f.next().unwrap_or("");
    if hex.len() != length * 2 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) || f.next().is_some()
    {
        return Err(invalid("response carries invalid data or length"));
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| invalid("invalid hex")))
        .collect()
}

pub fn receive_with(
    size: usize,
    expected_sha: &str,
    out: &Path,
    mut request: impl FnMut(&str) -> io::Result<String>,
) -> io::Result<PathBuf> {
    if !valid_sha(expected_sha) || !(1..=LIMIT).contains(&size) {
        return Err(invalid("invalid size or expected SHA-256"));
    }
    let start = Instant::now();
    let mut data = Vec::with_capacity(size);
    while data.len() != size {
        if start.elapsed() >= Duration::from_secs(45) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "transfer timed out",
            ));
        }
        let offset = data.len();
        let line = request(&format!("FILE_GET {offset}\n"))?;
        data.extend(data_chunk(&line, offset, CHUNK.min(size - offset))?);
    }
    let actual_sha = format!("{:x}", Sha256::digest(&data));
    if !actual_sha.eq_ignore_ascii_case(expected_sha) {
        return Err(invalid("SHA-256 mismatch; nothing saved"));
    }
    let target = out.join(NAME);
    let mut temp = tempfile::Builder::new()
        .prefix(".pico-link-")
        .tempfile_in(out)?;
    temp.write_all(&data)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(&target).map_err(|e| e.error)?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_and_chunk_validation() {
        assert_eq!(file_size("FILE pico-approved.bin 1024").unwrap(), 1024);
        for line in [
            "FILE ../settings.toml 3",
            "FILE pico-approved.bin 0",
            "FILE pico-approved.bin 1025",
        ] {
            assert!(file_size(line).is_err());
        }
        assert!(data_chunk("DATA 16 41", 0, 1).is_err());
        assert!(data_chunk("DATA 0 4x", 0, 1).is_err());
        assert!(data_chunk("DATA 0 4142", 0, 1).is_err());
    }

    #[test]
    fn only_verified_payload_is_saved_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let data: Vec<_> = (0..=255).cycle().take(1024).collect();
        let hash = format!("{:x}", Sha256::digest(&data));
        let mock = |req: &str| {
            let off: usize = req
                .trim_end()
                .strip_prefix("FILE_GET ")
                .unwrap()
                .parse()
                .unwrap();
            let chunk = data[off..(off + CHUNK).min(data.len())]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            Ok(format!("DATA {off} {chunk}"))
        };
        let path = receive_with(data.len(), &hash, dir.path(), mock).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), data);
        assert!(receive_with(data.len(), &hash, dir.path(), mock).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), data);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn disconnect_or_mismatch_leaves_no_files() {
        let dir = tempfile::tempdir().unwrap();
        let hash = "00".repeat(32);
        assert!(receive_with(1, &hash, dir.path(), |_| Ok("DATA 0 41".into())).is_err());
        assert!(receive_with(1, &hash, dir.path(), |_| Err(
            io::ErrorKind::NotConnected.into()
        ))
        .is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn serial_framing_rejects_nonprintable_response() {
        struct Fake(std::io::Cursor<Vec<u8>>, Vec<u8>);
        impl Read for Fake {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.0.read(buf)
            }
        }
        impl Write for Fake {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.1.write(buf)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut ok = Fake(
            std::io::Cursor::new(b"FILE pico-approved.bin 1\r\n".into()),
            vec![],
        );
        assert_eq!(
            transaction(&mut ok, "FILE_META\n").unwrap(),
            "FILE pico-approved.bin 1"
        );
        assert_eq!(ok.1, b"FILE_META\n");
        let mut bad = Fake(std::io::Cursor::new(b"FILE\x1b[0m\n".into()), vec![]);
        assert!(transaction(&mut bad, "FILE_META\n").is_err());
    }
}
