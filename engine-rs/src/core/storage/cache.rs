//! Kotlin `DesktopCache`: files the app ships, installed under `<cache>/<namespace>/<content hash>/`.

use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use super::Storage;

impl Storage {
    /// Kotlin `DesktopCache.installVersionedFiles`: `files` are (relative path, contents).
    pub fn install_versioned_files(&self, namespace: &str, files: &[(&str, &[u8])]) -> io::Result<PathBuf> {
        if files.is_empty() {
            return Err(invalid("no files"));
        }
        let directory = self.versioned_directory(namespace, files)?;
        for (relative, bytes) in files {
            let target = resolve_target(&directory, relative)?;
            if fs::read(&target).is_ok_and(|current| current == *bytes) {
                continue;
            }
            write_atomically(&target, |pending| pending.write_all(bytes))?;
        }
        Ok(directory)
    }

    /// Kotlin `DesktopCache.installVersionedResources`: `resources` are (relative path, source file). The
    /// version comes from size and change time; a file already installed is left alone.
    pub fn install_versioned_resources(&self, namespace: &str, resources: &[(&str, &Path)]) -> io::Result<PathBuf> {
        if resources.is_empty() {
            return Err(invalid("no resources"));
        }
        let mut stamps = Vec::new();
        for (relative, source) in resources {
            let metadata = fs::metadata(source)?;
            let modified = metadata.modified()?.duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            stamps.push((*relative, format!("{}:{modified}", metadata.len())));
        }
        let inputs: Vec<(&str, &[u8])> = stamps.iter().map(|(path, stamp)| (*path, stamp.as_bytes())).collect();
        let directory = self.versioned_directory(namespace, &inputs)?;
        for (relative, source) in resources {
            let target = resolve_target(&directory, relative)?;
            if !target.exists() {
                let mut input = fs::File::open(source)?;
                write_atomically(&target, |pending| io::copy(&mut input, pending).map(|_| ()))?;
            }
        }
        Ok(directory)
    }

    fn versioned_directory(&self, namespace: &str, inputs: &[(&str, &[u8])]) -> io::Result<PathBuf> {
        if namespace.trim().is_empty() {
            return Err(invalid("blank namespace"));
        }
        let mut sorted: Vec<&(&str, &[u8])> = inputs.iter().collect();
        sorted.sort_by_key(|(path, _)| path.encode_utf16().collect::<Vec<u16>>());
        let mut digest = Sha256::new();
        for (path, bytes) in sorted {
            digest.update(path.as_bytes());
            digest.update([0u8]);
            digest.update(bytes);
        }
        let version = &hex::encode(digest.finalize())[..24];
        Ok(resolve_target(self.cache_dir(), namespace)?.join(version))
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_string())
}

/// `relative` below `directory`, refusing anything that would leave it.
fn resolve_target(directory: &Path, relative: &str) -> io::Result<PathBuf> {
    let mut target = directory.to_path_buf();
    let mut depth = 0;
    for part in Path::new(relative).components() {
        match part {
            Component::Normal(name) => {
                target.push(name);
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => {
                target.pop();
                depth -= 1;
            }
            _ => return Err(invalid("path leaves the cache folder")),
        }
    }
    Ok(target)
}

fn write_atomically(target: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<()>) -> io::Result<()> {
    let parent = target.parent().ok_or_else(|| invalid("no parent folder"))?;
    fs::create_dir_all(parent)?;
    let name = target.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let pending = parent.join(format!("{name}{:016x}.part", rand::random::<u64>()));
    let result = fs::File::create(&pending)
        .and_then(|mut file| write(&mut file))
        .and_then(|_| fs::rename(&pending, target));
    let _ = fs::remove_file(&pending);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_by_content_and_refuses_escapes() {
        let storage = Storage::temporary().unwrap();
        let first = storage.install_versioned_files("ui", &[("a/b.txt", b"1")]).unwrap();
        assert_eq!(fs::read(first.join("a/b.txt")).unwrap(), b"1");
        fs::write(first.join("a/b.txt"), b"broken").unwrap();
        assert_eq!(storage.install_versioned_files("ui", &[("a/b.txt", b"1")]).unwrap(), first);
        assert_eq!(fs::read(first.join("a/b.txt")).unwrap(), b"1");
        assert_ne!(storage.install_versioned_files("ui", &[("a/b.txt", b"2")]).unwrap(), first);
        assert!(storage.install_versioned_files("ui", &[("../x", b"1")]).is_err());
    }

    #[test]
    fn file_resources_are_installed_once_per_version() {
        let storage = Storage::temporary().unwrap();
        let work = tempfile::tempdir().unwrap();
        let source = work.path().join("lib.bin");
        fs::write(&source, [9u8, 8, 7]).unwrap();
        let first = storage.install_versioned_resources("res", &[("lib.bin", source.as_path())]).unwrap();
        assert_eq!(fs::read(first.join("lib.bin")).unwrap(), [9u8, 8, 7]);
        assert_eq!(storage.install_versioned_resources("res", &[("lib.bin", source.as_path())]).unwrap(), first);
        fs::write(&source, [4u8, 5, 6, 7]).unwrap();
        let second = storage.install_versioned_resources("res", &[("lib.bin", source.as_path())]).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(second.join("lib.bin")).unwrap(), [4u8, 5, 6, 7]);
    }
}
