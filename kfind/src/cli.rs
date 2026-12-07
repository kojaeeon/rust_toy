use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use crate::exclusions::Prefixes;
use crate::{exclusions::Exclusions, ntfs, walk_filtered, Entry, Index, Query};

const MAGIC: &[u8; 8] = b"TOYNTFS1";
const FOLDER_MAGIC: &[u8; 8] = b"TOYFOLD1";
const FOLDER_INDEX: &str = "kfind-folders.idx";
const END: u8 = 0xff;
const MAX_PATH_BYTES: usize = 128 * 1024;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

struct IndexPaths {
    current: PathBuf,
    legacy: PathBuf,
}

fn index_paths(exe_dir: &Path, portable: bool) -> io::Result<IndexPaths> {
    if portable
        || ["kfind.portable", "toy-everything.portable"]
            .iter()
            .any(|name| exe_dir.join(name).is_file())
    {
        return Ok(IndexPaths {
            current: exe_dir.to_owned(),
            legacy: exe_dir.to_owned(),
        });
    }
    let local = std::env::var_os("LOCALAPPDATA")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Use --portable when LOCALAPPDATA is unavailable",
            )
        })?;
    Ok(IndexPaths {
        current: local.join("kfind"),
        legacy: local.join("ToyEverything"),
    })
}

fn executable_index_paths(portable: bool) -> io::Result<IndexPaths> {
    let exe = std::env::current_exe()?;
    index_paths(
        exe.parent()
            .ok_or_else(|| invalid("Cannot locate the executable directory"))?,
        portable,
    )
}

#[cfg(any(windows, test))]
fn index_file(directory: &Path, drive: char) -> PathBuf {
    directory.join(format!("kfind-{drive}.idx"))
}

impl IndexPaths {
    fn open(&self, suffix: &str) -> io::Result<Option<(BufReader<File>, PathBuf)>> {
        for path in [
            self.current.join(format!("kfind-{suffix}.idx")),
            self.legacy.join(format!("toy-everything-{suffix}.idx")),
        ] {
            match File::open(&path) {
                Ok(file) => return Ok(Some((BufReader::new(file), path))),
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", path.display()))),
            }
        }
        Ok(None)
    }
}

fn write_header(out: &mut impl Write, magic: &[u8; 8], serial: u32) -> io::Result<()> {
    out.write_all(magic)?;
    out.write_all(&serial.to_le_bytes())
}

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

fn read_header(input: &mut impl Read, magic: &[u8; 8]) -> io::Result<u32> {
    let mut header = [0u8; 12];
    input.read_exact(&mut header)?;
    if &header[..8] != magic {
        return Err(invalid("Unrecognized index format; rebuild that index"));
    }
    Ok(u32::from_le_bytes(header[8..].try_into().unwrap()))
}

fn read_records(
    input: &mut impl Read,
    mut visit: impl FnMut(&str, bool) -> io::Result<()>,
) -> io::Result<()> {
    let mut bytes = Vec::new();
    loop {
        let mut tag = [0];
        input.read_exact(&mut tag)?;
        match tag[0] {
            END => return Ok(()),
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
        visit(path, tag[0] == 1)?;
    }
}

#[cfg(test)]
fn find_matches(
    input: &mut impl Read,
    query: &WhereQuery,
    stdout: &mut impl Write,
    mut seen: Option<&mut HashSet<String>>,
) -> io::Result<usize> {
    let mut matches = 0;
    read_records(input, |path, directory| {
        if query.matches(path, directory)
            && seen
                .as_mut()
                .is_none_or(|paths| paths.insert(path.to_owned()))
        {
            writeln!(stdout, "{path}")?;
            matches += 1;
        }
        Ok(())
    })?;
    Ok(matches)
}

fn write_index<T>(
    target: &Path,
    magic: &[u8; 8],
    serial: u32,
    fill: impl FnOnce(&mut BufWriter<File>, &Path) -> io::Result<T>,
) -> io::Result<T> {
    let directory = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| invalid("Invalid index directory"))?;
    fs::create_dir_all(directory)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = directory.join(format!(".kfind-{}-{stamp}.tmp", std::process::id()));
    let file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let result = (|| {
        let mut buffer = BufWriter::new(file);
        write_header(&mut buffer, magic, serial)?;
        let data = fill(&mut buffer, &tmp)?;
        buffer.write_all(&[END])?;
        buffer.flush()?;
        buffer.get_ref().sync_all()?;
        drop(buffer);
        fs::rename(&tmp, target)?;
        Ok(data)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(windows)]
fn rebuild(directory: &Path, drive: char, exclude: &Prefixes) -> io::Result<usize> {
    let serial = ntfs::serial(drive)?;
    write_index(&index_file(directory, drive), MAGIC, serial, |buffer, _| {
        let mut count = 0;
        ntfs::enumerate(drive, |path, is_dir| {
            if !exclude.matches(&path) {
                write_record(buffer, &path, is_dir)?;
                count += 1;
            }
            Ok(())
        })?;
        if ntfs::serial(drive)? != serial {
            return Err(invalid("The drive changed while indexing"));
        }
        Ok(count)
    })
}

fn index_folders(directory: &Path, roots: &[String]) -> io::Result<usize> {
    let rules = Exclusions::load(directory)?;
    if roots.is_empty() || roots.iter().any(|r| r.trim().is_empty()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Specify at least one folder or drive root",
        ));
    }
    let target = directory.join(FOLDER_INDEX);
    let old_target = directory.join("toy-everything-folders.idx");
    let (count, skipped) = write_index(&target, FOLDER_MAGIC, 0, |buffer, temporary| {
        let mut count = 0;
        let mut skipped = 0;
        for root in roots {
            #[cfg(windows)]
            let expanded = if root.len() == 2
                && root.ends_with(':')
                && root.as_bytes()[0].is_ascii_alphabetic()
            {
                format!("{root}\\")
            } else {
                root.clone()
            };
            #[cfg(windows)]
            let root = &expanded;
            eprintln!("Indexing {root} ...");
            let walk_skipped = walk_filtered(
                Path::new(root),
                |path| rules.index.matches(path),
                |path, is_dir, _| {
                    if path == target || path == temporary || path == old_target {
                        return Ok(());
                    }
                    match write_record(buffer, &path, is_dir) {
                        Ok(()) => count += 1,
                        Err(error) if error.kind() == io::ErrorKind::InvalidData => skipped += 1,
                        Err(error) => return Err(error),
                    };
                    Ok(())
                },
            )
            .map_err(|error| io::Error::new(error.kind(), format!("{root}: {error}")))?;
            skipped += walk_skipped;
        }
        Ok((count, skipped))
    })?;
    eprintln!("{count} entries, {skipped} skipped -> {}", target.display());
    Ok(count)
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
    let rules = Exclusions::load(directory)?;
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
        match rebuild(directory, drive, &rules.index) {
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

pub enum WhereQuery {
    Text(Query),
    Glob { pattern: Vec<char>, full_path: bool },
}

fn fold_path(value: &str) -> String {
    value.replace('\\', "/").to_lowercase()
}

impl WhereQuery {
    pub fn desktop(input: &str) -> Self {
        let input = input.trim();
        if let Some(query) = Self::wildcard(input) {
            query
        } else {
            Self::Text(Query::parse(input))
        }
    }

    fn wildcard(input: &str) -> Option<Self> {
        if !input.contains(['*', '?'])
            || input.contains('"')
            || ["ext:", "path:", "file:", "folder:"]
                .iter()
                .any(|prefix| input.to_ascii_lowercase().starts_with(prefix))
        {
            return None;
        }
        Some(Self::Glob {
            pattern: fold_path(input).chars().collect(),
            full_path: input.contains(['\\', '/']),
        })
    }

    pub fn matches_entry(&self, entry: &Entry) -> bool {
        match self {
            Self::Text(query) => query.matches(entry),
            Self::Glob { pattern, full_path } => glob(
                pattern,
                &if *full_path {
                    &entry.path_key
                } else {
                    &entry.name_key
                }
                .chars()
                .collect::<Vec<_>>(),
            ),
        }
    }

    pub fn highlights(&self, name: &str) -> Vec<std::ops::Range<usize>> {
        match self {
            Self::Text(query) => crate::highlight_ranges(name, &query.names),
            Self::Glob { pattern, full_path } => {
                let start = if *full_path {
                    pattern.iter().rposition(|c| *c == '/').map_or(0, |n| n + 1)
                } else {
                    0
                };
                let terms: Vec<String> = pattern[start..]
                    .split(|c| matches!(*c, '*' | '?'))
                    .filter(|part| !part.is_empty())
                    .map(|part| part.iter().collect())
                    .collect();
                crate::highlight_ranges(name, &terms)
            }
        }
    }

    fn parse(args: &[String]) -> io::Result<Self> {
        if args.is_empty() || args.iter().all(|s| s.trim().is_empty()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Provide a name or pattern",
            ));
        }
        if let [single] = args {
            if let Some(query) = Self::wildcard(single) {
                return Ok(query);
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

fn visit_indexes(
    paths: &IndexPaths,
    mut visit: impl FnMut(&str, bool) -> io::Result<()>,
) -> io::Result<()> {
    let rules = Exclusions::load(&paths.current)?;
    let mut read = 0;
    for (suffix, drive) in ('A'..='Z')
        .map(|d| (d.to_string(), Some(d)))
        .chain(std::iter::once(("folders".into(), None)))
    {
        let Some((mut input, path)) = paths.open(&suffix)? else {
            continue;
        };
        let result = (|| -> io::Result<()> {
            let serial = read_header(
                &mut input,
                if drive.is_some() { MAGIC } else { FOLDER_MAGIC },
            )?;
            if drive.is_some_and(|d| !volume_matches(d, serial)) {
                return Ok(());
            }
            read_records(&mut input, |entry, is_dir| {
                if !rules.hidden(entry) {
                    visit(entry, is_dir)?;
                }
                Ok(())
            })?;
            read += 1;
            Ok(())
        })();
        result.map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    }
    if read == 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "No usable index in {}; run --index-folder or --index-ntfs first",
                paths.current.display()
            ),
        ));
    }
    Ok(())
}

/// Open existing CLI snapshots without accessing original file contents or rebuilding an index.
pub fn desktop_index(portable: bool) -> io::Result<Index> {
    load_index(&executable_index_paths(portable)?)
}

fn load_index(paths: &IndexPaths) -> io::Result<Index> {
    let mut index = Index::default();
    visit_indexes(paths, |path, directory| {
        index
            .entries
            .push(Entry::new(PathBuf::from(path), directory, None));
        Ok(())
    })?;
    index.entries.sort_unstable_by(|a, b| {
        a.name_key
            .cmp(&b.name_key)
            .then_with(|| a.path_key.cmp(&b.path_key))
    });
    index.entries.dedup_by(|a, b| {
        #[cfg(windows)]
        {
            a.path_key == b.path_key
        }
        #[cfg(not(windows))]
        {
            a.path == b.path
        }
    });
    Ok(index)
}

fn where_index(paths: &IndexPaths, args: &[String]) -> io::Result<i32> {
    let query = WhereQuery::parse(args)?;
    write_where_results(paths, &query, &mut BufWriter::new(io::stdout().lock()))
}

fn write_where_results(
    paths: &IndexPaths,
    query: &WhereQuery,
    output: &mut impl Write,
) -> io::Result<i32> {
    let mut seen = HashSet::new();
    visit_indexes(paths, |path, directory| {
        if query.matches(path, directory) {
            #[cfg(windows)]
            let key = fold_path(path);
            #[cfg(not(windows))]
            let key = path.to_owned();
            if seen.insert(key) {
                writeln!(output, "{path}")?;
            }
        }
        Ok(())
    })?;
    output.flush()?;
    Ok(if seen.is_empty() { 1 } else { 0 })
}

/// Return None for a desktop invocation with no command.
pub fn run_command() -> Option<i32> {
    let mut args: Vec<_> = std::env::args_os().skip(1).collect();
    if !args.iter().any(|arg| {
        [
            "--index-ntfs",
            "--index-folder",
            "where",
            "--where",
            "--help",
            "-h",
        ]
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
            println!("kfind [--portable]   (open the search window)\nkfind [--portable] --index-ntfs [C: D: ...]\nkfind [--portable] --index-folder <path> [more paths...]\nkfind [--portable] where <name or pattern>\nExclusions: kfind.toml in the index directory (index_exclude, display_exclude)");
            return Ok(0);
        }
        let paths = executable_index_paths(portable)?;
        match mode.as_str() {
            "--index-ntfs" => {
                let mut drives: Vec<_> = rest
                    .iter()
                    .map(|arg| parse_drive(arg))
                    .collect::<Result<_, _>>()?;
                drives.sort_unstable();
                drives.dedup();
                index_ntfs(&paths.current, &drives)
            }
            "--index-folder" => index_folders(&paths.current, rest).map(|_| 0),
            "where" | "--where" => where_index(&paths, rest),
            _ => Err(invalid("Run --help for command syntax")),
        }
    })();
    Some(match result {
        Ok(status) => status,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(e) => {
            eprintln!("kfind: {e}");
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
        let directory = index_paths(root, true).unwrap().current;
        assert_eq!(directory, root);
        assert_eq!(index_file(&directory, 'D'), root.join("kfind-D.idx"));
        assert_eq!(parse_drive(r"d:\").unwrap(), 'D');
        assert!(parse_drive(r"C:\Folder").is_err());
    }

    #[test]
    fn folder_snapshot_recurses_deduplicates_and_survives_failed_rebuild() {
        let root = std::env::temp_dir().join(format!("toy-folder-test-{}", std::process::id()));
        let cache = root.join("portable");
        let nested = root.join("src").join("한글");
        fs::create_dir_all(&nested).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(nested.join("query.SQL"), b"not read by indexer").unwrap();
        let roots = [
            root.join("src").to_string_lossy().into_owned(),
            nested.to_string_lossy().into_owned(),
        ];
        assert_eq!(index_folders(&cache, &roots).unwrap(), 3);
        let index = cache.join(FOLDER_INDEX);
        let saved = fs::read(&index).unwrap();
        let mut input = saved.as_slice();
        assert_eq!(read_header(&mut input, FOLDER_MAGIC).unwrap(), 0);
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let query = WhereQuery::parse(&["*.sql".into()]).unwrap();
        assert_eq!(
            find_matches(&mut input, &query, &mut out, Some(&mut seen)).unwrap(),
            1
        );
        assert!(String::from_utf8(out)
            .unwrap()
            .trim()
            .ends_with("query.SQL"));
        assert!(index_folders(&cache, &["".into()]).is_err());
        assert!(index_folders(
            &cache,
            &[root.join("missing").to_string_lossy().into_owned()]
        )
        .is_err());
        assert_eq!(fs::read(index).unwrap(), saved);
    }

    #[test]
    fn exclusions_skip_subtrees_on_disk_and_hide_existing_records_until_removed() {
        let base = std::env::temp_dir().join(format!(
            "kfind-exclude-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(base.clone());
        let root = base.join("root");
        for folder in ["cache", "cache2", "archive"] {
            fs::create_dir_all(root.join(folder)).unwrap();
            fs::write(root.join(folder).join(format!("{folder}.sql")), "").unwrap();
        }
        let cache = base.join("index");
        let paths = IndexPaths {
            current: cache.clone(),
            legacy: cache.clone(),
        };
        let roots = [root.to_str().unwrap().to_owned()];
        assert_eq!(index_folders(&cache, &roots).unwrap(), 6);
        let root = fs::canonicalize(root).unwrap();
        let config = cache.join("kfind.toml");
        fs::write(
            &config,
            format!(
                "index_exclude = ['{}']\ndisplay_exclude = ['{}']\n",
                root.join("cache").display(),
                root.join("archive").display()
            ),
        )
        .unwrap();
        let names = |index: Index| {
            index
                .entries
                .into_iter()
                .map(|e| e.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(load_index(&paths).unwrap()), ["cache2", "cache2.sql"]);
        let mut found = Vec::new();
        assert_eq!(
            write_where_results(&paths, &WhereQuery::desktop("*.sql"), &mut found).unwrap(),
            0
        );
        let only_path = String::from_utf8(found).unwrap();
        assert_eq!(only_path.lines().count(), 1);
        assert!(only_path.trim_end().ends_with("cache2.sql"));
        assert_eq!(index_folders(&cache, &roots).unwrap(), 4);

        fs::remove_file(&config).unwrap();
        assert_eq!(
            names(load_index(&paths).unwrap()),
            ["archive", "archive.sql", "cache2", "cache2.sql"]
        );
        let snapshot = fs::read(cache.join(FOLDER_INDEX)).unwrap();
        fs::write(&config, "index_exluded = []").unwrap();
        assert!(index_folders(&cache, &roots).is_err());
        assert!(load_index(&paths).is_err());
        assert_eq!(fs::read(cache.join(FOLDER_INDEX)).unwrap(), snapshot);
    }

    #[test]
    fn desktop_reuses_legacy_portable_snapshot_and_prefers_kfind_snapshot() {
        let root = std::env::temp_dir().join(format!("kfind-migrate-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let fixture = root.join("data");
        fs::create_dir_all(&fixture).unwrap();
        let legacy = fixture.join("정기점검-OLD.SQL");
        let current = fixture.join("정기점검-NEW.SQL");
        let cache = root.join("portable");
        fs::create_dir_all(&cache).unwrap();
        fn save(file: &Path, paths: &[&Path]) {
            write_index(file, FOLDER_MAGIC, 0, |out, _| {
                for path in paths {
                    write_record(out, path, false)?;
                }
                Ok(())
            })
            .unwrap();
        }
        let old_file = cache.join("toy-everything-folders.idx");
        save(&old_file, &[&legacy, &legacy]);
        fs::write(cache.join("toy-everything.portable"), "").unwrap();
        let paths = index_paths(&cache, false).unwrap();
        assert_eq!(paths.current, cache);
        let old_bytes = fs::read(&old_file).unwrap();
        let index = load_index(&paths).unwrap();
        assert_eq!(index.entries.len(), 1);
        assert_eq!(index.entries[0].path, legacy);
        // The listed file does not exist. No original directory was scanned.
        assert!(!legacy.exists());
        save(&cache.join(FOLDER_INDEX), &[&current]);
        let index = load_index(&paths).unwrap();
        assert_eq!(index.entries.len(), 1);
        assert_eq!(index.entries[0].path, current);
        assert_eq!(fs::read(&old_file).unwrap(), old_bytes);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn desktop_query_highlights_only_filename_terms_at_utf8_boundaries() {
        let file = Entry::new(PathBuf::from("정기점검/정기점검-Report.SQL"), false, None);
        let query = WhereQuery::desktop("정기점검 report ext:sql");
        assert!(query.matches_entry(&file));
        let ranges = query.highlights(&file.name);
        assert_eq!(
            ranges
                .iter()
                .map(|r| &file.name[r.clone()])
                .collect::<Vec<_>>(),
            ["정기점검", "Report"]
        );
        let glob = WhereQuery::desktop("*.sql");
        assert!(glob.matches_entry(&file));
        assert_eq!(&file.name[glob.highlights(&file.name)[0].clone()], ".SQL");
        let expansion = WhereQuery::desktop("i");
        assert_eq!(&"İş.txt"[expansion.highlights("İş.txt")[0].clone()], "İ");
    }

    #[test]
    fn cached_where_supports_case_insensitive_wildcards_and_paths() {
        let mut bytes = Vec::new();
        write_header(&mut bytes, MAGIC, 42).unwrap();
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
            assert_eq!(read_header(&mut input, MAGIC).unwrap(), 42);
            let mut out = Vec::new();
            let found = find_matches(
                &mut input,
                &WhereQuery::parse(&[selector.into()]).unwrap(),
                &mut out,
                None,
            )
            .unwrap();
            assert_eq!(found, usize::from(!expected.is_empty()));
            assert_eq!(String::from_utf8(out).unwrap(), expected);
        }
        let mut truncated = &bytes[12..bytes.len() - 1];
        assert!(find_matches(
            &mut truncated,
            &WhereQuery::parse(&["*.sql".into()]).unwrap(),
            &mut Vec::new(),
            None,
        )
        .is_err());
    }
}
