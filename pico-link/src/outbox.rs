use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::protocol::{write_upload_block, UPLOAD_BLOCK};

pub(crate) const MAX_SIZE: u64 = 200_000_000;
const MAX_FILES: usize = 64;
const MAX_LINE: usize = 256;
const IDLE: Duration = Duration::from_secs(5);
const WHOLE: Duration = Duration::from_secs(4 * 60 * 60);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Item {
    pub id: String,
    pub size: u64,
    pub crc: u32,
    pub registered: String,
    pub name: String,
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

pub(crate) fn name_valid(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 180
        || name.starts_with([' ', '.'])
        || name.ends_with([' ', '.'])
        || name.chars().any(|c| {
            c.is_control()
            || "<>:\"/\\|?*\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}"
                .contains(c)
        })
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].into_iter().any(|p| {
        stem.strip_prefix(p).is_some_and(|s| {
            let mut chars = s.chars();
            chars.next().is_some_and(|c| "0123456789¹²³".contains(c)) && chars.next().is_none()
        })
    })
}

fn parse_item(line: &str) -> io::Result<Item> {
    let mut p = line.splitn(6, ' ');
    let (Some("ITEM"), Some(id), Some(size), Some(crc), Some(registered), Some(name)) =
        (p.next(), p.next(), p.next(), p.next(), p.next(), p.next())
    else {
        return Err(invalid("invalid file-list item"));
    };
    if !crate::valid_id(id)
        || !name_valid(name)
        || !size.bytes().all(|b| b.is_ascii_digit())
        || crc.len() != 8
        || !crc.bytes().all(|b| b.is_ascii_hexdigit())
        || chrono::DateTime::parse_from_rfc3339(registered).is_err()
    {
        return Err(invalid("invalid file-list field"));
    }
    let size: u64 = size.parse().map_err(|_| invalid("invalid file size"))?;
    if size > MAX_SIZE {
        return Err(invalid("file exceeds 200 MB limit"));
    }
    Ok(Item {
        id: id.into(),
        size,
        crc: u32::from_str_radix(crc, 16).unwrap(),
        registered: registered.into(),
        name: name.into(),
    })
}

struct Wire<'a, T: ?Sized> {
    inner: BufReader<&'a mut T>,
    until: Instant,
    idle: Instant,
}

impl<'a, T: Read + Write + ?Sized> Wire<'a, T> {
    fn send(port: &'a mut T, request: &str) -> io::Result<Self> {
        port.write_all(request.as_bytes())?;
        let now = Instant::now();
        Ok(Self {
            inner: BufReader::with_capacity(4096, port),
            until: now + WHOLE,
            idle: now + IDLE,
        })
    }

    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            let now = Instant::now();
            if now >= self.until || now >= self.idle {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Pico response timed out",
                ));
            }
            match self.inner.fill_buf() {
                Ok([]) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "connection closed",
                    ))
                }
                Ok(data) => {
                    let count = data.len().min(out.len());
                    out[..count].copy_from_slice(&data[..count]);
                    self.inner.consume(count);
                    self.idle = Instant::now() + IDLE;
                    return Ok(count);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut
                            | io::ErrorKind::WouldBlock
                            | io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(e),
            }
        }
    }

    fn line(&mut self) -> io::Result<String> {
        let mut out = Vec::with_capacity(64);
        let mut b = [0];
        while out.len() < MAX_LINE {
            self.read(&mut b)?;
            if b[0] == b'\n' {
                let line = String::from_utf8(out).map_err(|_| invalid("invalid UTF-8 response"))?;
                if let Some(code) = line.strip_prefix("ERR ") {
                    let reason = match code {
                        "WIFI_OFFLINE" => "Pico Wi-Fi is offline",
                        "SENDER_OFFLINE" => "Pi outbox is unreachable",
                        "AUTH" => "Pi rejected the Pico outbox token",
                        "ITEM_CHANGED" => "item changed or was removed; refresh the list",
                        "REQUEST" => "outbox protocol rejected the request",
                        "UPLOAD_DISABLED" => {
                            "Pi inbox is disabled; check the sender's --inbox option"
                        }
                        "EXISTS" => "a file with that name already exists in Pi inbox",
                        "NAME" => "Pi rejected the filename",
                        "SIZE" => "Pi rejected the file size",
                        "INTEGRITY" => "Pi rejected the CRC32 or transfer length",
                        "STORAGE" => "Pi failed to write to its inbox",
                        "TIMEOUT" => "Pi inbox timed out",
                        _ => "unknown outbox error",
                    };
                    return Err(io::Error::other(reason));
                }
                return Ok(line);
            }
            out.push(b[0]);
        }
        Err(invalid("Pico response line exceeds limit"))
    }
}

pub(crate) fn files(port: &mut (impl Read + Write + ?Sized)) -> io::Result<Vec<Item>> {
    let mut wire = Wire::send(port, "PL3 FILES\n")?;
    let mut items: Vec<Item> = Vec::new();
    loop {
        let line = wire.line()?;
        if line == "END" {
            return Ok(items);
        }
        if items.len() == MAX_FILES {
            return Err(invalid("file list exceeds limit"));
        }
        let item = parse_item(&line)?;
        if items.iter().any(|old| old.id == item.id) {
            return Err(invalid("duplicate file ID"));
        }
        items.push(item);
    }
}

pub(crate) fn receive(
    port: &mut (impl Read + Write + ?Sized),
    item: &Item,
    dir: &Path,
    mut progress: impl FnMut(u64),
) -> io::Result<PathBuf> {
    if !name_valid(&item.name) || !crate::valid_id(&item.id) || item.size > MAX_SIZE {
        return Err(invalid("invalid file metadata"));
    }
    let path = dir.join(&item.name);
    ensure_absent(&path)?;
    let mut output = tempfile::Builder::new()
        .prefix(".pico-")
        .suffix(".part")
        .tempfile_in(dir)?;
    let mut wire = Wire::send(
        port,
        &format!("PL3 GET {} {} {:08x}\n", item.id, item.size, item.crc),
    )?;
    if wire.line()? != format!("BEGIN {} {:08x}", item.size, item.crc) {
        return Err(invalid("file changed before transfer"));
    }
    let mut crc = crc32fast::Hasher::new();
    let mut count = 0;
    let mut buf = [0_u8; 4096];
    while count < item.size {
        let limit = (item.size - count).min(buf.len() as u64) as usize;
        let n = wire.read(&mut buf[..limit])?;
        output.write_all(&buf[..n])?;
        crc.update(&buf[..n]);
        count += n as u64;
        progress(count);
    }
    if wire.line()? != "END" || crc.finalize() != item.crc {
        return Err(invalid("CRC32 or transfer length mismatch"));
    }
    output.as_file().sync_all()?;
    output.persist_noclobber(&path).map_err(|e| e.error)?;
    Ok(path)
}

pub(crate) fn checksum(input: &mut impl Read, size: u64) -> io::Result<u32> {
    let mut crc = crc32fast::Hasher::new();
    let mut remaining = size;
    let mut data = [0u8; 64 * 1024];
    while remaining != 0 {
        let limit = remaining.min(data.len() as u64) as usize;
        input.read_exact(&mut data[..limit])?;
        crc.update(&data[..limit]);
        remaining -= limit as u64;
    }
    if input.read(&mut data[..1])? != 0 {
        return Err(invalid("local file changed while reading it"));
    }
    Ok(crc.finalize())
}

pub(crate) fn upload(
    port: &mut (impl Read + Write + ?Sized),
    input: &mut impl Read,
    name: &str,
    size: u64,
    crc: u32,
    mut progress: impl FnMut(u64),
) -> io::Result<()> {
    if !name_valid(name) || size > MAX_SIZE {
        return Err(invalid("invalid upload filename or size"));
    }
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(name.len() * 2);
    for byte in name.bytes() {
        write!(&mut encoded, "{byte:02x}").unwrap();
    }
    let mut wire = Wire::send(port, &format!("PL3 PUT {size} {crc:08x} {encoded}\n"))?;
    if wire.line()? != "READY" {
        return Err(invalid("Pi did not accept the upload"));
    }
    let mut remaining = size;
    let mut data = vec![0u8; UPLOAD_BLOCK];
    while remaining != 0 {
        let limit = remaining.min(data.len() as u64) as usize;
        input.read_exact(&mut data[..limit])?;
        write_upload_block(wire.inner.get_mut(), &data[..limit])?;
        if wire.line()? != "ACK" {
            return Err(invalid("Pi did not accept the upload block"));
        }
        remaining -= limit as u64;
        progress(size - remaining);
    }
    if input.read(&mut data[..1])? != 0 {
        return Err(invalid(
            "local file changed while sending it; upload not committed",
        ));
    }
    wire.inner.get_mut().write_all(b"END\n")?;
    if wire.line()? != "STORED" {
        return Err(invalid(
            "Pi storage was not confirmed; check the inbox before retrying",
        ));
    }
    Ok(())
}

pub(crate) fn ensure_absent(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "output file already exists",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "F0123456789AB";
    const CRC: u32 = 0x352441c2;
    fn item() -> Item {
        parse_item("ITEM F0123456789AB 3 352441c2 2026-12-07T00:00:00+00:00 테스트 결과.csv")
            .unwrap()
    }

    #[derive(Default)]
    struct Mock {
        read: io::Cursor<Vec<u8>>,
        written: Vec<u8>,
    }
    fn mock(b: &[u8]) -> Mock {
        Mock {
            read: io::Cursor::new(b.to_vec()),
            ..Default::default()
        }
    }
    impl Read for Mock {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            let n = b.len().min(7);
            self.read.read(&mut b[..n])
        }
    }
    impl Write for Mock {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.written.write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn bounded_list_accepts_utf8_and_utc() {
        let mut m = mock(
            "ITEM F0123456789AB 3 352441c2 2026-12-07T00:00:00+00:00 테스트 결과.csv\nEND\n"
                .as_bytes(),
        );
        assert_eq!(files(&mut m).unwrap(), vec![item()]);
        assert_eq!(m.written, b"PL3 FILES\n");
        assert!(files(&mut mock(&[b'X'; 300])).is_err());
    }

    #[test]
    fn max_200_mb_is_accepted_and_streamed_and_one_extra_byte_rejected() {
        let data = [b'x'; 100_000];
        let mut crc = crc32fast::Hasher::new();
        for _ in 0..2000 {
            crc.update(&data);
        }
        let crc = crc.finalize();
        let line = |size| format!("ITEM {ID} {size} {crc:08x} 2026-12-07T00:00:00+00:00 max.bin");
        let entry = parse_item(&line(200_000_000)).unwrap();
        assert!(parse_item(&line(200_000_001)).is_err());

        struct Stream {
            reader: Box<dyn Read>,
            sent: Vec<u8>,
        }
        impl Read for Stream {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                self.reader.read(out)
            }
        }
        impl Write for Stream {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.sent.write(buf)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let header = io::Cursor::new(format!("BEGIN 200000000 {crc:08x}\n").into_bytes());
        let payload = io::repeat(b'x').take(200_000_000);
        let reader = header.chain(payload).chain(b"END\n".as_slice());
        let mut port = Stream {
            reader: Box::new(reader),
            sent: vec![],
        };
        let tmp = tempfile::tempdir().unwrap();
        let mut progress = 0;
        let path = receive(&mut port, &entry, tmp.path(), |count| progress = count).unwrap();
        assert_eq!(path.metadata().unwrap().len(), 200_000_000);
        assert_eq!(progress, 200_000_000);
        assert_eq!(
            port.sent,
            format!("PL3 GET {ID} 200000000 {crc:08x}\n").as_bytes()
        );
    }

    #[test]
    fn upload_commits_only_after_all_blocks_are_acknowledged() {
        let data = vec![b'x'; 5000];
        let crc = checksum(&mut data.as_slice(), data.len() as u64).unwrap();
        let mut m = mock(b"READY\nACK\nSTORED\n");
        let mut sizes = vec![];
        upload(
            &mut m,
            &mut data.as_slice(),
            "자료.bin",
            5000,
            crc,
            |bytes| sizes.push(bytes),
        )
        .unwrap();
        assert_eq!(sizes, vec![5000]);
        let index = m.written.iter().position(|b| *b == b'\n').unwrap() + 1;
        assert_eq!(
            &m.written[..index],
            format!("PL3 PUT 5000 {crc:08x} ec9e90eba38c2e62696e\n").as_bytes()
        );
        assert_eq!(&m.written[index..index + data.len()], data);
        assert_eq!(&m.written[index + data.len()..], b"END\n");
    }

    #[test]
    fn upload_acks_at_64_kib_boundaries() {
        for size in [0, 1, 4097, 65_535, 65_536, 65_537, 131_072, 131_073] {
            let data = vec![0xa7; size];
            let mut reply = b"READY\n".to_vec();
            for _ in 0..size.div_ceil(65_536) {
                reply.extend_from_slice(b"ACK\n");
            }
            reply.extend_from_slice(b"STORED\n");
            let mut m = mock(&reply);
            let mut progress = vec![];
            upload(&mut m, &mut data.as_slice(), "sample.bin", size as u64, 1, |n| progress.push(n)).unwrap();
            let expected: Vec<u64> = (1..=size.div_ceil(65_536))
                .map(|n| size.min(n * 65_536) as u64).collect();
            assert_eq!(progress, expected, "size {size}");
            assert!(m.written.ends_with(b"END\n"));
        }
    }

    #[test]
    fn upload_rejections_and_changed_source_do_not_commit() {
        assert!(checksum(&mut b"abcd".as_slice(), 3).is_err());
        for fixture in [
            b"ERR UPLOAD_DISABLED\n".as_slice(),
            b"READY\nERR STORAGE\n",
            b"READY\nACK\n",
        ] {
            let mut m = mock(fixture);
            assert!(upload(&mut m, &mut b"changed".as_slice(), "file", 3, 1, |_| {}).is_err());
            assert!(!m.written.ends_with(b"END\n"));
        }
        let mut m = mock(b"READY\nACK\n");
        assert!(upload(&mut m, &mut b"abc".as_slice(), "file", 3, 1, |_| {}).is_err());
        assert!(m.written.ends_with(b"END\n")); // ACK isn't proof of storage.
    }

    #[test]
    fn blocks_traversal_and_windows_special_names() {
        for name in [
            "../x",
            "C:ads",
            "x/y",
            "COM1.txt",
            "prn.txt",
            "AUX .zip",
            "LPT².txt",
            "x.",
            "a\u{202e}txt",
        ] {
            assert!(!name_valid(name), "{name}");
        }
        assert!(name_valid("자료 1.csv"));
    }

    #[test]
    fn saves_binary_and_reports_bytes() {
        let temp = tempfile::tempdir().unwrap();
        let mut m = mock(b"BEGIN 3 352441c2\nabcEND\n");
        let mut progress = 0;
        let path = receive(&mut m, &item(), temp.path(), |n| progress = n).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"abc");
        assert_eq!(progress, 3);
        assert_eq!(m.written, format!("PL3 GET {ID} 3 {CRC:08x}\n").as_bytes());
        assert_eq!(temp.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn corrupt_interrupted_changed_and_extra_byte_leave_no_file() {
        for fixture in [
            b"BEGIN 3 352441c2\nxyzEND\n".as_slice(),
            b"BEGIN 3 352441c2\nab",
            b"BEGIN 4 352441c2\nabcEND\n",
            b"BEGIN 3 352441c2\nabcxEND\n",
            b"ERR ITEM_CHANGED\n",
        ] {
            let temp = tempfile::tempdir().unwrap();
            assert!(receive(&mut mock(fixture), &item(), temp.path(), |_| {}).is_err());
            assert_eq!(temp.path().read_dir().unwrap().count(), 0);
        }
    }

    #[test]
    fn no_clobber_even_when_destination_appears_mid_transfer() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join(item().name);
        let mut m = mock(b"BEGIN 3 352441c2\nabcEND\n");
        assert!(receive(&mut m, &item(), temp.path(), |_| std::fs::write(
            &target, b"old"
        )
        .unwrap())
        .is_err());
        assert_eq!(std::fs::read(target).unwrap(), b"old");
        assert_eq!(temp.path().read_dir().unwrap().count(), 1);
    }
}
