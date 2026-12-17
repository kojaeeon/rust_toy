//! Receipt-only PL5 signals. The peer supplies a key, never a file path or command.
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::Path,
};

const MAX_RECEIPT_BYTES: u64 = 1024;
const MAX_RECEIPTS: usize = 10_000;
const MAX_ENTRIES_TO_SCAN: usize = 20_000;
const MAX_KEY: usize = 48;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum SignalOp {
    Signal,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignalCommand {
    id: String,
    #[serde(rename = "op")]
    _op: SignalOp,
    args: SignalArgs,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignalArgs {
    kind: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Receipt {
    id: String,
    kind: String,
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "작업 신호 형식 또는 저장 경로가 올바르지 않습니다.",
    )
}

fn valid_receipt_id(id: &str) -> bool {
    if !crate::telegram::valid_id(id) {
        return false;
    }
    let key = id.to_ascii_uppercase();
    !matches!(key.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !["COM", "LPT"].into_iter().any(|prefix| {
            key.strip_prefix(prefix).is_some_and(|suffix| {
                suffix.len() == 1 && matches!(suffix.as_bytes()[0], b'1'..=b'9')
            })
        })
}

fn valid_kind(kind: &str) -> bool {
    let bytes = kind.as_bytes();
    if !(1..=MAX_KEY).contains(&bytes.len()) || !bytes[0].is_ascii_lowercase() {
        return false;
    }
    let mut separator = false;
    for &byte in &bytes[1..] {
        if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
            separator = false;
        } else if !separator && matches!(byte, b'.' | b'_' | b'-') {
            separator = true;
        } else {
            return false;
        }
    }
    !separator
}

pub(crate) fn decode_command(body: &[u8]) -> Option<String> {
    let signal: SignalCommand = serde_json::from_slice(body).ok()?;
    if valid_receipt_id(&signal.id) && valid_kind(&signal.args.kind) {
        Some(signal.args.kind)
    } else {
        None
    }
}

fn non_reparse(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        !meta.file_type().is_symlink() && meta.file_attributes() & 0x400 == 0
    }
    #[cfg(not(windows))]
    {
        !meta.file_type().is_symlink()
    }
}

fn ensure_directory(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || !non_reparse(&meta) {
        return Err(invalid());
    }
    Ok(())
}

fn open_lock(path: &Path) -> io::Result<File> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || !non_reparse(&meta) => return Err(invalid()),
        Ok(_) => (),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let lock = options.open(path)?;
    let meta = lock.metadata()?;
    if !meta.is_file() || !non_reparse(&meta) {
        return Err(invalid());
    }
    lock.lock()?;
    Ok(lock)
}

fn verify_existing(path: &Path, receipt: &Receipt) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || !non_reparse(&meta) || !(1..=MAX_RECEIPT_BYTES).contains(&meta.len()) {
        return Err(invalid());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || !non_reparse(&meta) {
        return Err(invalid());
    }
    let mut data = Vec::new();
    file.take(MAX_RECEIPT_BYTES + 1).read_to_end(&mut data)?;
    let existing: Receipt = serde_json::from_slice(&data).map_err(|_| invalid())?;
    if data.len() as u64 > MAX_RECEIPT_BYTES || &existing != receipt {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "이 ID의 작업 신호가 다른 내용으로 이미 저장되어 있습니다.",
        ));
    }
    Ok(())
}

fn durable_publish(temp: tempfile::NamedTempFile, destination: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, SetFileAttributesW, FILE_ATTRIBUTE_NORMAL, MOVEFILE_WRITE_THROUGH,
        };

        let (file, path) = temp.into_parts();
        drop(file);
        let source: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let destination: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: paths are NUL-terminated UTF-16 arrays kept alive by this scope.
        // The staging file lives in the destination directory; do not request
        // replacement or a cross-volume copy.
        if unsafe { SetFileAttributesW(source.as_ptr(), FILE_ATTRIBUTE_NORMAL) } == 0
            || unsafe {
                MoveFileExW(
                    source.as_ptr(),
                    destination.as_ptr(),
                    MOVEFILE_WRITE_THROUGH,
                )
            } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let file = temp
            .persist_noclobber(destination)
            .map_err(|err| err.error)?;
        file.sync_all()?;
        File::open(destination.parent().ok_or_else(invalid)?)?.sync_all()
    }
}

pub(crate) fn store(pico_root: &Path, id: &str, kind: &str) -> io::Result<()> {
    if !pico_root.is_absolute() || !valid_receipt_id(id) || !valid_kind(kind) {
        return Err(invalid());
    }
    ensure_directory(pico_root)?;
    let directory = pico_root.join("script-signals");
    ensure_directory(&directory)?;
    let _lock = open_lock(&directory.join(".receipt.lock"))?;
    let receipt = Receipt {
        id: id.into(),
        kind: kind.into(),
    };
    let filename = format!("{id}.json");
    let destination = directory.join(&filename);

    let mut count = 0;
    for (seen, entry) in fs::read_dir(&directory)?.enumerate() {
        if seen >= MAX_ENTRIES_TO_SCAN {
            return Err(io::Error::other("작업 신호 폴더 항목이 너무 많습니다."));
        }
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.eq_ignore_ascii_case(&filename) {
            // Windows would open a different-case sibling via the same path.
            // Do not acknowledge that sibling as this receipt.
            if name != filename {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "대소문자만 다른 작업 신호 ID가 이미 저장되어 있습니다.",
                ));
            }
            return verify_existing(&destination, &receipt);
        }
        if name.to_ascii_lowercase().ends_with(".json") {
            count += 1;
        }
    }
    if count >= MAX_RECEIPTS {
        return Err(io::Error::other(
            "작업 신호 보관 한도(10,000건)에 도달했습니다. 기존 기록을 자동 삭제하지 않습니다.",
        ));
    }

    let data = serde_json::to_vec(&receipt).map_err(io::Error::other)?;
    if data.len() as u64 > MAX_RECEIPT_BYTES {
        return Err(invalid());
    }
    let mut temp = tempfile::Builder::new()
        .prefix(".receipt-")
        .suffix(".tmp")
        .tempfile_in(&directory)?;
    temp.as_file_mut().write_all(&data)?;
    temp.as_file().sync_all()?;
    durable_publish(temp, &destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_exact_signal_frame_and_narrow_key() {
        assert_eq!(
            decode_command(br#"{"id":"sig-2-123","op":"signal","args":{"kind":"ods.prepare"}}"#),
            Some("ods.prepare".into())
        );
        for sample in [
            r#"{"id":"../x","op":"signal","args":{"kind":"ods.prepare"}}"#,
            r#"{"id":"NUL","op":"signal","args":{"kind":"ods.prepare"}}"#,
            r#"{"id":"s","op":"signal","args":{"kind":"../script.ps1"}}"#,
            r#"{"id":"s","op":"signal","args":{"kind":"file C:\temp"}}"#,
            r#"{"id":"s","op":"signal","args":{"kind":"ods__prepare"}}"#,
            r#"{"id":"s","op":"signal","args":{"kind":"ods.PREPARE"}}"#,
            r#"{"id":"s","op":"signal","args":{"kind":"a."}}"#,
            r#"{"id":"s","op":"signal","args":{"kind":"ods.prepare","body":"anything"}}"#,
            r#"{"id":"s","op":"signal","args":{"kind":"ods.prepare","kind":"b"}}"#,
            r#"{"id":"s","op":"signal","args":{"kind":"ods.prepare"},"text":"other"}"#,
            r#"{"id":"s","id":"v","op":"signal","args":{"kind":"ods.prepare"}}"#,
        ] {
            assert_eq!(decode_command(sample.as_bytes()), None, "{sample}");
        }
        assert!(valid_kind(&"x".repeat(48)));
        assert!(!valid_kind(&"x".repeat(49)));
    }

    #[test]
    fn publishes_exact_receipt_and_never_overwrites_duplicate_or_conflict() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("PicoLink");
        store(&root, "sig-1-35", "ods.prepare").unwrap();
        let path = root.join("script-signals/sig-1-35.json");
        let originals = fs::read(&path).unwrap();
        assert_eq!(originals, br#"{"id":"sig-1-35","kind":"ods.prepare"}"#);
        store(&root, "sig-1-35", "ods.prepare").unwrap();
        assert!(store(&root, "sig-1-35", "ods.report").is_err());
        assert!(store(&root, "SIG-1-35", "ods.prepare").is_err());
        assert!(store(&root, "COM1", "ods.prepare").is_err());
        assert_eq!(fs::read(&path).unwrap(), originals);
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
    }

    #[test]
    fn cannot_accept_altered_or_oversized_existing_file() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("PicoLink");
        store(&root, "a", "ods.prepare").unwrap();
        let path = root.join("script-signals/a.json");
        fs::write(
            &path,
            b"{\"id\":\"a\",\"kind\":\"ods.prepare\",\"extra\":true}",
        )
        .unwrap();
        assert!(store(&root, "a", "ods.prepare").is_err());
        fs::write(&path, vec![b'x'; MAX_RECEIPT_BYTES as usize + 1]).unwrap();
        assert!(store(&root, "a", "ods.prepare").is_err());
        assert_eq!(fs::metadata(&path).unwrap().len(), MAX_RECEIPT_BYTES + 1);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_receipt_folder_and_existing_receipt() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("PicoLink");
        fs::create_dir(&root).unwrap();
        let directory = root.join("script-signals");
        let outside = home.path().join("elsewhere");
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, &directory).unwrap();
        assert!(store(&root, "a", "ods.prepare").is_err());
        fs::remove_file(&directory).unwrap();
        fs::create_dir(&directory).unwrap();
        let file = outside.join("a.json");
        fs::write(&file, br#"{"id":"a","kind":"ods.prepare"}"#).unwrap();
        std::os::unix::fs::symlink(&file, directory.join("a.json")).unwrap();
        assert!(store(&root, "a", "ods.prepare").is_err());
    }
}
