use std::fs;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::fs::{FsResult, io_error};

pub fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

pub fn sha256_str(text: &str) -> String {
    sha256_bytes(text.as_bytes())
}

pub fn sha256_file(path: &Path) -> FsResult<String> {
    let mut file = fs::File::open(path).map_err(io_error("open", path))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(io_error("read", path))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(to_hex(&hasher.finalize()))
}

pub struct StreamingHasher {
    inner: Sha256,
}

impl Default for StreamingHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamingHasher {
    pub fn new() -> Self {
        Self {
            inner: Sha256::new(),
        }
    }

    pub fn update(&mut self, bytes: &[u8]) {
        self.inner.update(bytes);
    }

    pub fn finish(self) -> String {
        to_hex(&self.inner.finalize())
    }
}

pub fn hash_dir(root: &Path) -> FsResult<String> {
    let mut files = Vec::new();
    collect_files(root, Path::new(""), &mut files)?;
    files.sort();
    let mut hasher = Sha256::new();
    for rel in files {
        let normalized = rel.to_string_lossy().replace('\\', "/");
        hasher.update(normalized.as_bytes());
        hasher.update([0u8]);
        hasher.update(sha256_file(&root.join(&rel))?.as_bytes());
        hasher.update([0u8]);
    }
    Ok(to_hex(&hasher.finalize()))
}

fn collect_files(root: &Path, rel: &Path, out: &mut Vec<std::path::PathBuf>) -> FsResult<()> {
    let dir = root.join(rel);
    for entry in fs::read_dir(&dir).map_err(io_error("read directory", &dir))? {
        let entry = entry.map_err(io_error("read directory", &dir))?;
        let file_type = entry
            .file_type()
            .map_err(io_error("inspect", &entry.path()))?;
        let child = rel.join(entry.file_name());
        if file_type.is_dir() {
            collect_files(root, &child, out)?;
        } else if file_type.is_file() {
            out.push(child);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_digest() {
        assert_eq!(
            sha256_str("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn dir_hash_is_stable_and_content_sensitive() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "a").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub").join("b.txt"), "b").unwrap();
        let first = hash_dir(dir.path()).unwrap();
        assert_eq!(first, hash_dir(dir.path()).unwrap());
        std::fs::write(dir.path().join("a.txt"), "changed").unwrap();
        assert_ne!(first, hash_dir(dir.path()).unwrap());
    }
}
