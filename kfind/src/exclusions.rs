use std::{fs, io, path::Path};

#[derive(Default)]
pub(crate) struct Exclusions {
    pub index: Prefixes,
    pub display: Prefixes,
}

#[derive(Default)]
pub(crate) struct Prefixes(Vec<String>);

impl Exclusions {
    pub fn load(directory: &Path) -> io::Result<Self> {
        let file = directory.join("kfind.toml");
        let source = match fs::read_to_string(&file) {
            Ok(source) => source,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", file.display()))),
        };
        Self::parse(&source, cfg!(windows)).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {e}", file.display()),
            )
        })
    }

    fn parse(source: &str, windows: bool) -> Result<Self, String> {
        let doc = source
            .trim_start_matches('\u{feff}')
            .parse::<toml_edit::Document<String>>()
            .map_err(|e| e.to_string())?;
        let mut rules = Self::default();
        for (key, value) in doc.iter() {
            let target = match key {
                "index_exclude" => &mut rules.index,
                "display_exclude" => &mut rules.display,
                _ => return Err(format!("Unknown setting: {key}")),
            };
            let paths = value
                .as_array()
                .ok_or_else(|| format!("{key} must be an array of paths"))?;
            for path in paths {
                let path = path
                    .as_str()
                    .ok_or_else(|| format!("{key} entries must be strings"))?;
                target.0.push(normalize(path, windows).ok_or_else(|| {
                    format!("{key} requires an absolute path without . or ..: {path:?}")
                })?);
            }
            target.0.sort_unstable();
            target.0.dedup();
        }
        Ok(rules)
    }

    pub fn hidden(&self, path: &str) -> bool {
        self.index.matches_str(path, cfg!(windows)) || self.display.matches_str(path, cfg!(windows))
    }
}

impl Prefixes {
    pub fn matches(&self, path: &Path) -> bool {
        !self.0.is_empty() && self.matches_str(&path.to_string_lossy(), cfg!(windows))
    }

    fn matches_str(&self, path: &str, windows: bool) -> bool {
        if self.0.is_empty() {
            return false;
        }
        normalize(path, windows).is_some_and(|path| {
            self.0.iter().any(|prefix| {
                path == *prefix
                    || path
                        .strip_prefix(prefix)
                        .is_some_and(|rest| prefix.ends_with('/') || rest.starts_with('/'))
            })
        })
    }
}

fn normalize(path: &str, windows: bool) -> Option<String> {
    if path.contains('\0') {
        return None;
    }
    let (root, rest) = if windows {
        let path = path.replace('\\', "/").to_lowercase();
        let path = if let Some(unc) = path.strip_prefix("//?/unc/") {
            format!("//{unc}")
        } else {
            path.strip_prefix("//?/").unwrap_or(&path).to_owned()
        };
        if let Some(unc) = path.strip_prefix("//") {
            let mut parts = unc.split('/').filter(|s| !s.is_empty());
            let server = parts.next()?;
            let share = parts.next()?;
            if [server, share]
                .iter()
                .any(|x| matches!(*x, "." | ".." | "?"))
            {
                return None;
            }
            (
                format!("//{server}/{share}"),
                parts.collect::<Vec<_>>().join("/"),
            )
        } else if path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && matches!(
                path.as_bytes().get(1..),
                Some(b":") | Some([b':', b'/', ..])
            )
        {
            (path[..2].to_owned(), path[2..].to_owned())
        } else {
            return None;
        }
    } else {
        (String::new(), path.strip_prefix('/')?.to_owned())
    };
    let mut components = rest.split('/').filter(|s| !s.is_empty());
    if components.clone().any(|s| matches!(s, "." | "..")) {
        return None;
    }
    let mut key = root;
    if let Some(first) = components.next() {
        key.push('/');
        key.push_str(first);
        for part in components {
            key.push('/');
            key.push_str(part);
        }
    } else if key.is_empty() || key.ends_with(':') {
        key.push('/');
    }
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_whole_windows_components_and_normalizes_drive_and_unc_paths() {
        let cfg = Exclusions::parse(
            r#"
index_exclude = ['C:\Work\캐시\', 'D:']
display_exclude = ['\\server\share\숨김']
"#,
            true,
        )
        .unwrap();
        assert!(cfg.index.matches_str(r"c:/work/캐시/a.txt", true));
        assert!(cfg.index.matches_str(r"\\?\C:\WORK\캐시", true));
        assert!(!cfg.index.matches_str(r"C:\Work\캐시2\a.txt", true));
        assert!(cfg.index.matches_str(r"D:\a", true));
        assert!(cfg
            .display
            .matches_str(r"\\?\UNC\SERVER\share\숨김\a", true));
        assert!(!cfg.index.matches_str(r"\\server\share\숨김\a", true));
    }

    #[test]
    fn rejects_typos_relative_paths_and_invalid_toml() {
        for source in [
            "display_exclude = [1]",
            "index_exlude = []",
            "index_exclude = ['C:relative']",
            "index_exclude = ['C:/a/../b']",
            "display_exclude = [",
        ] {
            assert!(Exclusions::parse(source, true).is_err(), "{source}");
        }
        assert!(Exclusions::parse("\u{feff}index_exclude = []", true).is_ok());
    }
}
