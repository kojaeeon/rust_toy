use std::fs::File;
#[cfg(windows)]
use std::fs::{self, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{ntfs, Entry, Query};

const MAGIC: &[u8; 8] = b"TOYNTFS1";
const END: u8 = 0xff;
const MAX_PATH_BYTES: usize = 128 * 1024;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn index_dir(exe_dir: &Path, portable: bool) -> io::Result<PathBuf> {
    if portable || exe_dir.join("toy-everything.portable").is_file() {
        return Ok(exe_dir.to_owned());
    }
    std::env::var_os("LOCALAPPDATA")
        .filter(|p| !p.is_empty())
        .map(|p| PathBuf::from(p).join("ToyEverything"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Use --portable when LOCALAPPDATA is unavailable",
            )
        })
}

fn index_file(directory: &Path, drive: char) -> PathBuf {
    directory.join(format!("toy-everything-{drive}.idx"))
}

#[cfg(any(test, windows))]
fn write_header(out: &mut impl Write, serial: u32) -> io::Result<()> {
    out.write_all(MAGIC)?;
    out.write_all(&serial.to_le_bytes())
}

#[cfg(any(test, windows))]
fn write_record(out: &mut impl Write, path: &Path, is_dir: bool) -> io::Result<()> {
    let text = path
        .to_str()
        .ok_or_else(|| invalid("Index path is not Unicode"))?;
    if text.is_empty() || text.len() > MAX_PATH_BYTES || text.chars().any(char::is_control) {
        return Err(invalid("Invalid index path"));
    }
    out.write_all(&[u8::from(is_dir)])?;
    out.write_all(&(text.len() as u32).to_le_bytes())?;
    out.write_all(text.as_bytes())
}

fn read_header(input: &mut impl Read) -> io::Result<u32> {
    let mut header = [0u8; 12];
    input.read_exact(&mut header)?;
    if &header[..8] != MAGIC {
        return Err(invalid(
            "Unrecognized index format; rebuild with --index-ntfs",
        ));
    }
    Ok(u32::from_le_bytes(header[8..].try_into().unwrap()))
}

fn find_matches(
    input: &mut impl Read,
    query: &WhereQuery,
    stdout: &mut impl Write,
) -> io::Result<usize> {
    let mut matches = 0;
    let mut bytes = Vec::new();
    loop {
        let mut tag = [0];
        input.read_exact(&mut tag)?;
        match tag[0] {
            END => return Ok(matches),
            0 | 1 => (),
            _ => return Err(invalid("Invalid index entry type")),
        }
        let mut length = [0; 4];
        input.read_exact(&mut length)?;
        let len = u32::from_le_bytes(length) as usize;
        if !(1..=MAX_PATH_BYTES).contains(&len) {
            return Err(invalid("Invalid index path length"));
        }
        bytes.resize(len, 0);
        input.read_exact(&mut bytes)?;
        let path =
            std::str::from_utf8(&bytes).map_err(|_| invalid("Invalid index path encoding"))?;
        if path.chars().any(char::is_control) {
            return Err(invalid("Invalid index path"));
        }
        if query.matches(path, tag[0] == 1) {
            writeln!(stdout, "{path}")?;
            matches += 1;
        }
    }
}

#[cfg(windows)]
fn rebuild(directory: &Path, drive: char) -> io::Result<usize> {
    let serial = ntfs::serial(drive)?;
    fs::create_dir_all(directory)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = directory.join(format!(
        ".toy-everything-{drive}-{}-{stamp}.tmp",
        std::process::id()
    ));
    let file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let result = (|| {
        let mut buffer = BufWriter::new(file);
        write_header(&mut buffer, serial)?;
        let count = ntfs::enumerate(drive, |path, is_dir| {
            write_record(&mut buffer, &path, is_dir)
        })?;
        if ntfs::serial(drive)? != serial {
            return Err(invalid("The drive changed while indexing"));
        }
        buffer.write_all(&[END])?;
        buffer.flush()?;
        buffer.get_ref().sync_all()?;
        drop(buffer);
        fs::rename(&tmp, index_file(directory, drive))?;
        Ok(count)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn parse_drive(value: &str) -> io::Result<char> {
    let letter = value
        .trim_end_matches(['\\', '/'])
        .strip_suffix(':')
        .unwrap_or(value);
    let bytes = letter.as_bytes();
    if bytes.len() == 1 && bytes[0].is_ascii_alphabetic() {
        return Ok(char::from(bytes[0].to_ascii_uppercase()));
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "Specify a drive as C: or D:",
    ))
}

#[cfg(windows)]
fn index_ntfs(directory: &Path, selected: &[char]) -> io::Result<i32> {
    let drives = if selected.is_empty() {
        ntfs::drives()?
    } else {
        selected.to_owned()
    };
    if drives.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No local NTFS drive found",
        ));
    }
    let mut failed = false;
    for drive in drives {
        match rebuild(directory, drive) {
            Ok(n) => eprintln!(
                "{drive}: {n} entries -> {}",
                index_file(directory, drive).display()
            ),
            Err(err) => {
                failed = true;
                eprintln!("{drive}: {err} (NTFS indexing requires an administrator PowerShell)");
            }
        }
    }
    Ok(if failed { 2 } else { 0 })
}

#[cfg(not(windows))]
fn index_ntfs(_directory: &Path, _selected: &[char]) -> io::Result<i32> {
    Err(ntfs::unsupported())
}

#[cfg(windows)]
fn volume_matches(drive: char, serial: u32) -> bool {
    ntfs::serial(drive).is_ok_and(|live| live == serial)
}
#[cfg(not(windows))]
fn volume_matches(_drive: char, _serial: u32) -> bool {
    true
}

enum WhereQuery {
    Text(Query),
    Glob { pattern: Vec<char>, full_path: bool },
}

fn fold_path(value: &str) -> String {
    value.replace('\\', "/").to_lowercase()
}

impl WhereQuery {
    fn parse(args: &[String]) -> io::Result<Self> {
        if args.is_empty() || args.iter().all(|s| s.trim().is_empty()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Provide a name or pattern",
            ));
        }
        if let [single] = args {
            if single.contains(['*', '?'])
                && !["ext:", "path:", "file:", "folder:"]
                    .iter()
                    .any(|p| single.starts_with(p))
            {
                let full_path = single.contains(['\\', '/']);
                return Ok(Self::Glob {
                    pattern: fold_path(single).chars().collect(),
                    full_path,
                });
            }
        }
        // One shell-quoted string with no filters is a filename phrase.
        let text = if args.len() == 1
            && !["ext:", "path:", "file:", "folder:"]
                .iter()
                .any(|term| args[0].to_lowercase().contains(term))
            && !args[0].contains('"')
        {
            format!("\"{}\"", args[0])
        } else {
            args.join(" ")
        };
        Ok(Self::Text(Query::parse(&text)))
    }

    fn matches(&self, path: &str, directory: bool) -> bool {
        match self {
            Self::Text(query) => {
                #[cfg(not(windows))]
                let normalized = path.replace('\\', "/");
                #[cfg(not(windows))]
                let path = normalized.as_str();
                query.matches(&Entry::new(PathBuf::from(path), directory, None))
            }
            Self::Glob { pattern, full_path } => {
                let entity = if *full_path {
                    path
                } else {
                    path.rsplit(['\\', '/']).next().unwrap_or(path)
                };
                glob(pattern, &fold_path(entity).chars().collect::<Vec<_>>())
            }
        }
    }
}

fn glob(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t, mut star, mut saved) = (0, 0, None, 0);
    while t < text.len() {
        if matches!(pattern.get(p), Some(&ch) if ch != '*' && (ch == '?' || ch == text[t])) {
            p += 1;
            t += 1;
        } else if pattern.get(p) == Some(&'*') {
            star = Some(p);
            p += 1;
            saved = t;
        } else if let Some(pos) = star {
            p = pos + 1;
            saved += 1;
            t = saved;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&ch| ch == '*')
}

fn where_index(directory: &Path, args: &[String]) -> io::Result<i32> {
    let query = WhereQuery::parse(args)?;
    let mut output = BufWriter::new(io::stdout().lock());
    let mut matches = 0;
    let mut read_drives = 0;
    for drive in 'A'..='Z' {
        let mut input = match File::open(index_file(directory, drive)) {
            Ok(file) => BufReader::new(file),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let serial = read_header(&mut input)?;
        if !volume_matches(drive, serial) {
            continue;
        }
        matches += find_matches(&mut input, &query, &mut output)?;
        read_drives += 1;
    }
    output.flush()?;
    if read_drives == 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "No usable index in {}; run --index-ntfs first",
                directory.display()
            ),
        ));
    }
    Ok(if matches == 0 { 1 } else { 0 })
}

/// Return None for the original desktop invocation, including a folder argument.
pub fn run_command() -> Option<i32> {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    if !args.iter().any(|arg| {
        ["--index-ntfs", "where", "--where", "--help", "-h"]
            .iter()
            .any(|key| arg == *key)
    }) {
        return None;
    }
    let portable = args.iter().any(|s| s == "--portable");
    args.retain(|s| s != "--portable");
    let result = (|| -> io::Result<i32> {
        let args: Vec<_> = args
            .into_iter()
            .map(|arg| {
                arg.into_string()
                    .map_err(|_| invalid("Arguments must be Unicode"))
            })
            .collect::<Result<_, _>>()?;
        let (mode, rest) = args
            .split_first()
            .ok_or_else(|| invalid("Missing command"))?;
        if matches!(mode.as_str(), "--help" | "-h") {
            println!("toy-everything [--portable] --index-ntfs [C: D: ...]\ntoy-everything [--portable] where <name or pattern>");
            return Ok(0);
        }
        let exe = std::env::current_exe()?;
        let directory = index_dir(
            exe.parent()
                .ok_or_else(|| invalid("Cannot locate the executable directory"))?,
            portable,
        )?;
        match mode.as_str() {
            "--index-ntfs" => {
                let mut drives: Vec<_> = rest
                    .iter()
                    .map(|arg| parse_drive(arg))
                    .collect::<Result<_, _>>()?;
                drives.sort_unstable();
                drives.dedup();
                index_ntfs(&directory, &drives)
            }
            "where" | "--where" => where_index(&directory, rest),
            _ => Err(invalid("Run --help for command syntax")),
        }
    })();
    Some(match result {
        Ok(status) => status,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(e) => {
            eprintln!("toy-everything: {e}");
            2
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_executable_folder_and_one_file_per_drive_in_portable_mode() {
        let root = Path::new("portable");
        let directory = index_dir(root, true).unwrap();
        assert_eq!(directory, root);
        assert_eq!(
            index_file(&directory, 'D'),
            root.join("toy-everything-D.idx")
        );
        assert_eq!(parse_drive(r"d:\").unwrap(), 'D');
        assert!(parse_drive(r"C:\Folder").is_err());
    }

    #[test]
    fn cached_where_supports_case_insensitive_wildcards_and_paths() {
        let mut bytes = Vec::new();
        write_header(&mut bytes, 42).unwrap();
        write_record(&mut bytes, Path::new(r"C:\자료\정의서.SQL"), false).unwrap();
        write_record(&mut bytes, Path::new(r"C:\자료\프로젝트"), true).unwrap();
        bytes.push(END);
        for (selector, expected) in [
            ("*.sql", "C:\\자료\\정의서.SQL\n"),
            ("정의서.sql", "C:\\자료\\정의서.SQL\n"),
            ("folder: 프로젝트", "C:\\자료\\프로젝트\n"),
            (r"C:\자료\*.sql", "C:\\자료\\정의서.SQL\n"),
            ("*.exe", ""),
        ] {
            let mut input = bytes.as_slice();
            assert_eq!(read_header(&mut input).unwrap(), 42);
            let mut out = Vec::new();
            let found = find_matches(
                &mut input,
                &WhereQuery::parse(&[selector.into()]).unwrap(),
                &mut out,
            )
            .unwrap();
            assert_eq!(found, usize::from(!expected.is_empty()));
            assert_eq!(String::from_utf8(out).unwrap(), expected);
        }
        let mut truncated = &bytes[12..bytes.len() - 1];
        assert!(find_matches(
            &mut truncated,
            &WhereQuery::parse(&["*.sql".into()]).unwrap(),
            &mut Vec::new()
        )
        .is_err());
    }
}
