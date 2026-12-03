//! Read-only Windows NTFS enumeration and path reconstruction.
use std::io;

#[cfg(any(test, windows))]
mod records {
    use super::io;
    use std::collections::{HashMap, HashSet};
    use std::path::{Path, PathBuf};

    pub type Nodes = HashMap<u64, Node>;
    pub struct Node {
        parent: u64,
        name: String,
        pub directory: bool,
    }
    const MFT_NUMBER_MASK: u64 = 0x0000_ffff_ffff_ffff;
    fn is_root(id: u64) -> bool {
        id & MFT_NUMBER_MASK == 5
    }

    fn malformed() -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, "Invalid NTFS enumeration data")
    }

    pub fn decode(mut bytes: &[u8], nodes: &mut Nodes) -> io::Result<u64> {
        let next = u64::from_le_bytes(bytes.get(..8).ok_or_else(malformed)?.try_into().unwrap());
        bytes = &bytes[8..];
        while !bytes.is_empty() {
            let length =
                u32::from_le_bytes(bytes.get(..4).ok_or_else(malformed)?.try_into().unwrap())
                    as usize;
            if length < 60 {
                return Err(malformed());
            }
            let record = bytes.get(..length).ok_or_else(malformed)?;
            bytes = &bytes[length..];
            if u16::from_le_bytes(record[4..6].try_into().unwrap()) != 2 {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Unsupported NTFS record version",
                ));
            }
            let id = u64::from_le_bytes(record[8..16].try_into().unwrap());
            let parent = u64::from_le_bytes(record[16..24].try_into().unwrap());
            let attrs = u32::from_le_bytes(record[52..56].try_into().unwrap());
            let name_len = u16::from_le_bytes(record[56..58].try_into().unwrap()) as usize;
            let offset = u16::from_le_bytes(record[58..60].try_into().unwrap()) as usize;
            if offset < 60 || name_len % 2 != 0 {
                return Err(malformed());
            }
            let name = record
                .get(offset..offset + name_len)
                .ok_or_else(malformed)?;
            let units: Vec<_> = name
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect();
            if let Ok(name) = String::from_utf16(&units) {
                if !name.is_empty()
                    && !matches!(name.as_str(), "." | "..")
                    && !name.contains(['/', '\\', ':'])
                    && !name.chars().any(char::is_control)
                {
                    nodes.insert(
                        id,
                        Node {
                            parent,
                            name,
                            directory: attrs & 0x10 != 0,
                        },
                    );
                }
            }
        }
        Ok(next)
    }

    fn directory_path(
        start: u64,
        root: &Path,
        nodes: &Nodes,
        memo: &mut HashMap<u64, Option<PathBuf>>,
    ) -> Option<PathBuf> {
        let mut next = start;
        let mut chain = Vec::new();
        let mut visited = HashSet::new();
        let mut path = loop {
            if is_root(next) {
                break Some(root.to_owned());
            }
            if let Some(cached) = memo.get(&next) {
                break cached.clone();
            }
            if !visited.insert(next) {
                break None;
            }
            let node = match nodes.get(&next) {
                Some(node) if node.directory => node,
                _ => break None,
            };
            chain.push((next, &node.name));
            next = node.parent;
        };
        for (id, name) in chain.into_iter().rev() {
            path = path.map(|p| p.join(name));
            memo.insert(id, path.clone());
        }
        path
    }

    pub fn paths(
        root: &Path,
        nodes: &Nodes,
        mut visit: impl FnMut(PathBuf, bool) -> io::Result<()>,
    ) -> io::Result<usize> {
        let mut count = 0;
        let mut memo = HashMap::new();
        for (&id, node) in nodes {
            if is_root(id) {
                continue;
            }
            if let Some(dir) = directory_path(node.parent, root, nodes, &mut memo) {
                visit(dir.join(&node.name), node.directory)?;
                count += 1;
            }
        }
        Ok(count)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        fn record(id: u64, parent: u64, name: &str, dir: bool) -> Vec<u8> {
            let utf16: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let len = (60 + utf16.len()).next_multiple_of(8);
            let mut r = vec![0; len];
            r[0..4].copy_from_slice(&(len as u32).to_le_bytes());
            r[4..6].copy_from_slice(&2u16.to_le_bytes());
            r[8..16].copy_from_slice(&id.to_le_bytes());
            r[16..24].copy_from_slice(&parent.to_le_bytes());
            r[52..56].copy_from_slice(&(if dir { 16u32 } else { 0 }).to_le_bytes());
            r[56..58].copy_from_slice(&(utf16.len() as u16).to_le_bytes());
            r[58..60].copy_from_slice(&60u16.to_le_bytes());
            r[60..60 + utf16.len()].copy_from_slice(&utf16);
            r
        }

        #[test]
        fn resolves_parent_records_even_when_out_of_order_and_skips_orphans_and_cycles() {
            let root_id = (7u64 << 48) | 5;
            let mut buf = 100u64.to_le_bytes().to_vec();
            buf.extend(record(25, 22, "정의서.sql", false));
            buf.extend(record(22, root_id, "자료", true));
            buf.extend(record(32, 40, "orphan", false));
            buf.extend(record(34, 35, "cycle-a", true));
            buf.extend(record(35, 34, "cycle-b", true));
            let mut nodes = Nodes::new();
            assert_eq!(decode(&buf, &mut nodes).unwrap(), 100);
            let mut found = Vec::new();
            assert_eq!(
                paths(Path::new("root"), &nodes, |p, _| {
                    found.push(p);
                    Ok(())
                })
                .unwrap(),
                2
            );
            assert!(found.contains(&Path::new("root").join("자료").join("정의서.sql")));
            assert!(decode(&buf[..buf.len() - 1], &mut Nodes::new()).is_err());
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::io;
    use super::records::{self, Nodes};
    use std::ffi::c_void;
    use std::fs::OpenOptions;
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use std::path::{Path, PathBuf};

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetVolumeInformationW(
            root: *const u16,
            name: *mut u16,
            name_size: u32,
            serial: *mut u32,
            max_component: *mut u32,
            flags: *mut u32,
            filesystem: *mut u16,
            filesystem_size: u32,
        ) -> i32;
        fn DeviceIoControl(
            handle: *mut c_void,
            code: u32,
            input: *const c_void,
            input_size: u32,
            output: *mut c_void,
            output_size: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
    }

    const FSCTL_ENUM_USN_DATA: u32 = 0x0009_00b3;
    const ERROR_HANDLE_EOF: i32 = 38;

    fn root(drive: char) -> String {
        format!(r"{drive}:\")
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn serial(drive: char) -> io::Result<u32> {
        let mut serial = 0;
        let mut fs = [0u16; 64];
        let root = wide(&root(drive));
        let ok = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                std::ptr::null_mut(),
                0,
                &mut serial,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs.as_mut_ptr(),
                fs.len() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let end = fs.iter().position(|&u| u == 0).unwrap_or(fs.len());
        if !String::from_utf16_lossy(&fs[..end]).eq_ignore_ascii_case("NTFS") {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Not an NTFS volume",
            ));
        }
        Ok(serial)
    }

    pub fn drives() -> io::Result<Vec<char>> {
        let mask = unsafe { GetLogicalDrives() };
        if mask == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((b'A'..=b'Z')
            .filter(|letter| mask & (1 << (letter - b'A')) != 0)
            .map(char::from)
            .filter(|&d| matches!(unsafe { GetDriveTypeW(wide(&root(d)).as_ptr()) }, 2 | 3))
            .filter(|&d| serial(d).is_ok())
            .collect())
    }

    #[repr(C)]
    struct EnumInput {
        start_file_reference: u64,
        low_usn: i64,
        high_usn: i64,
    }

    pub fn enumerate(
        drive: char,
        visit: impl FnMut(PathBuf, bool) -> io::Result<()>,
    ) -> io::Result<usize> {
        let volume = OpenOptions::new()
            .access_mode(0x8000_0000) // GENERIC_READ
            .share_mode(0x1 | 0x2 | 0x4) // allow read, write, delete by others
            .open(format!(r"\\.\{drive}:"))?;
        let mut input = EnumInput {
            start_file_reference: 0,
            low_usn: 0,
            high_usn: i64::MAX,
        };
        let mut nodes = Nodes::new();
        let mut buffer = vec![0u64; (1024 * 1024) / 8]; // aligned kernel output buffer
        loop {
            let mut returned = 0;
            let ok = unsafe {
                DeviceIoControl(
                    volume.as_raw_handle(),
                    FSCTL_ENUM_USN_DATA,
                    (&input as *const EnumInput).cast(),
                    std::mem::size_of::<EnumInput>() as u32,
                    buffer.as_mut_ptr().cast(),
                    (buffer.len() * 8) as u32,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_HANDLE_EOF) {
                    break;
                }
                return Err(error);
            }
            if returned as usize > buffer.len() * 8 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid NTFS response length",
                ));
            }
            let data = unsafe {
                std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), returned as usize)
            };
            let next = records::decode(data, &mut nodes)?;
            if data.len() == 8 {
                break;
            }
            if next <= input.start_file_reference {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "NTFS enumeration did not advance",
                ));
            }
            input.start_file_reference = next;
        }
        records::paths(Path::new(&root(drive)), &nodes, visit)
    }
}

#[cfg(windows)]
pub use windows::{drives, enumerate, serial};
#[cfg(not(windows))]
pub fn unsupported() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "NTFS indexing is available on Windows only",
    )
}
