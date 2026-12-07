use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub directory: bool,
    pub size: Option<u64>,
    name_key: String,
    path_key: String,
    ext_key: String,
}

impl Entry {
    fn new(path: PathBuf, directory: bool, size: Option<u64>) -> Self {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let name_key = name.to_lowercase();
        let path_key = path.to_string_lossy().replace('\\', "/").to_lowercase();
        let ext_key = if directory {
            String::new()
        } else {
            path.extension()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        Self {
            path,
            name,
            directory,
            size,
            name_key,
            path_key,
            ext_key,
        }
    }
}

#[derive(Default)]
pub struct Index {
    pub entries: Vec<Entry>,
    pub skipped: usize,
}

#[cfg(windows)]
fn skip_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
}
#[cfg(not(windows))]
fn skip_reparse(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

pub fn scan(root: &Path) -> io::Result<Index> {
    let mut index = Index::default();
    index.skipped = walk(root, |path, directory, size| {
        index.entries.push(Entry::new(path, directory, size));
        Ok(())
    })?;
    index.entries.sort_unstable_by(|a, b| {
        a.name_key
            .cmp(&b.name_key)
            .then_with(|| a.path_key.cmp(&b.path_key))
    });
    Ok(index)
}

pub(crate) fn walk(
    root: &Path,
    visit: impl FnMut(PathBuf, bool, Option<u64>) -> io::Result<()>,
) -> io::Result<usize> {
    walk_filtered(root, |_| false, visit)
}

pub(crate) fn walk_filtered(
    root: &Path,
    mut exclude: impl FnMut(&Path) -> bool,
    mut visit: impl FnMut(PathBuf, bool, Option<u64>) -> io::Result<()>,
) -> io::Result<usize> {
    if !fs::metadata(root)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Select a directory",
        ));
    }
    let root = fs::canonicalize(root)?;
    #[cfg(windows)]
    let root = {
        // Keep Shell/Explorer compatible drive and UNC forms, not a verbatim path prefix.
        let display = root.to_str();
        if let Some(unc) = display.and_then(|p| p.strip_prefix(r"\\?\UNC\")) {
            PathBuf::from(format!(r"\\{unc}"))
        } else if let Some(drive) = display
            .and_then(|p| p.strip_prefix(r"\\?\"))
            .filter(|p| p.as_bytes().get(1) == Some(&b':'))
        {
            PathBuf::from(drive)
        } else {
            root
        }
    };
    if exclude(&root) {
        return Ok(0);
    }
    let mut pending = Vec::new();
    let mut children = fs::read_dir(root)?;
    let mut skipped = 0;
    loop {
        for child in children {
            let Ok(child) = child else {
                skipped += 1;
                continue;
            };
            let path = child.path();
            if exclude(&path) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                skipped += 1;
                continue;
            };
            if skip_reparse(&meta) {
                skipped += 1;
                continue;
            }
            if meta.is_dir() {
                pending.push(path.clone());
                visit(path, true, None)?;
            } else if meta.is_file() {
                visit(path, false, Some(meta.len()))?;
            }
        }
        loop {
            let Some(path) = pending.pop() else {
                return Ok(skipped);
            };
            match fs::read_dir(path) {
                Ok(next) => {
                    children = next;
                    break;
                }
                Err(_) => skipped += 1,
            }
        }
    }
}

#[derive(Default)]
pub struct Query {
    names: Vec<String>,
    paths: Vec<String>,
    extensions: Vec<Vec<String>>,
    directory: Option<bool>,
    impossible: bool,
}

impl Query {
    pub fn parse(input: &str) -> Self {
        let mut query = Self::default();
        let mut quoted = false;
        let mut token = String::new();
        for ch in input.chars().chain(std::iter::once(' ')) {
            match ch {
                '"' => quoted = !quoted,
                ch if ch.is_whitespace() && !quoted => query.add(std::mem::take(&mut token)),
                ch => token.push(ch),
            }
        }
        query.add(token.trim_end().to_owned());
        query
    }

    fn add(&mut self, token: String) {
        let token = token.to_lowercase();
        match token.as_str() {
            "" => (),
            "file:" | "folder:" => {
                let is_dir = token == "folder:";
                self.impossible |= self.directory.is_some_and(|old| old != is_dir);
                self.directory = Some(is_dir);
            }
            _ if token.starts_with("ext:") => {
                let extensions: Vec<_> = token[4..]
                    .split(';')
                    .map(|ext| ext.trim().trim_start_matches('.').to_owned())
                    .filter(|ext| !ext.is_empty())
                    .collect();
                if !extensions.is_empty() {
                    self.extensions.push(extensions);
                }
            }
            _ if token.starts_with("path:") => {
                let path = token[5..].replace('\\', "/");
                if !path.is_empty() {
                    self.paths.push(path);
                }
            }
            _ if token.contains('/') || token.contains('\\') => {
                self.paths.push(token.replace('\\', "/"))
            }
            _ => self.names.push(token),
        }
    }

    pub fn matches(&self, entry: &Entry) -> bool {
        !self.impossible
            && self.directory.is_none_or(|d| entry.directory == d)
            && self.names.iter().all(|n| entry.name_key.contains(n))
            && self.paths.iter().all(|p| entry.path_key.contains(p))
            && self
                .extensions
                .iter()
                .all(|group| group.contains(&entry.ext_key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_case_insensitively_by_name_path_type_and_extension() {
        let file = Entry::new(
            PathBuf::from("Work Project/src/Account Service.Java"),
            false,
            Some(13),
        );
        let folder = Entry::new(PathBuf::from("backup/src"), true, None);
        assert!(
            Query::parse(r#"file: "Account Service" path:"work project\src" ext:SQL;java"#)
                .matches(&file)
        );
        assert!(Query::parse("account ext:.java").matches(&file));
        assert!(!Query::parse("account ext:sql").matches(&file));
        assert!(!Query::parse("folder: account").matches(&file));
        assert!(!Query::parse("folder: file:").matches(&file));
        assert!(Query::parse("folder: src").matches(&folder));
        assert!(!Query::parse("folder: ext:java").matches(&folder));
    }

    #[test]
    fn scan_indexes_file_size_and_ignores_directory_symlinks() {
        let root = std::env::temp_dir().join(format!("toy-everything-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/example.sql"), b"select 1").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&root, root.join("cycle")).unwrap();
        let index = scan(&root).unwrap();
        assert_eq!(index.entries.len(), 2);
        assert_eq!(
            index.entries.iter().find(|e| !e.directory).unwrap().size,
            Some(8)
        );
        assert!(scan(&root.join("src/example.sql")).is_err());
        #[cfg(unix)]
        assert_eq!(index.skipped, 1);
    }
}

/// Return merged UTF-8 byte ranges for matched filename segments.
fn highlight_ranges(name: &str, terms: &[String]) -> Vec<std::ops::Range<usize>> {
    if terms.is_empty() {
        return Vec::new();
    }
    let folded = name.to_lowercase();
    let mut map = Vec::with_capacity(folded.len());
    for (start, ch) in name.char_indices() {
        let end = start + ch.len_utf8();
        for lowered in ch.to_lowercase() {
            map.extend(std::iter::repeat_n((start, end), lowered.len_utf8()));
        }
    }
    let mut hits = Vec::new();
    for term in terms.iter().filter(|term| !term.is_empty()) {
        for (start, matched) in folded.match_indices(term) {
            let end = start + matched.len() - 1;
            if let (Some(&(first, _)), Some(&(_, last))) = (map.get(start), map.get(end)) {
                hits.push(first..last);
            }
        }
    }
    hits.sort_unstable_by_key(|r| r.start);
    let mut merged: Vec<std::ops::Range<usize>> = Vec::new();
    for next in hits {
        match merged.last_mut() {
            Some(last) if last.end >= next.start => last.end = last.end.max(next.end),
            _ => merged.push(next),
        }
    }
    merged
}

pub mod cli;
mod exclusions;
mod ntfs;
