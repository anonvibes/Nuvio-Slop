//! Class data sharing: an archive of Java's loaded startup classes, so later launches skip that work.
//! Java 17 only accepts an archive for the exact folder it was built in, so it cannot ship in the
//! download. It is built on the user's computer, quietly, after a launch that did not have one.
//! Java checks the archive itself and starts normally if it is missing, damaged or out of date.

use std::{
    collections::hash_map::DefaultHasher,
    env,
    ffi::OsString,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, UNIX_EPOCH},
};
use tokio::process::Command;

const CLASS_LIST: &str = "cds-classes.lst";
/// Long enough for startup to be over before the archive is built.
const BUILD_DELAY: Duration = Duration::from_secs(60);

pub struct Archive {
    path: PathBuf,
    list: PathBuf,
    java: PathBuf,
    classpath: OsString,
}

impl Archive {
    /// `None` when this runtime has no class list, or the files cannot be read.
    pub fn new(runtime_dir: &Path, java: &Path, classpath: &Path, cache_dir: &Path) -> Option<Self> {
        let list = dunce::canonicalize(runtime_dir.join(CLASS_LIST)).ok()?;
        // The plain launcher next to the branded one.
        let java = java.with_file_name(if cfg!(windows) { "java.exe" } else { "java" });
        // A new name whenever Java, the class list or any jar (or its location) changes.
        let mut hasher = DefaultHasher::new();
        let jars = env::split_paths(classpath.as_os_str());
        let modules = java.parent()?.parent()?.join("lib").join("modules");
        for file in jars.chain([modules, list.clone()]) {
            let meta = fs::metadata(&file).ok()?;
            let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            (file, meta.len(), modified.as_secs()).hash(&mut hasher);
        }
        Some(Self {
            path: cache_dir.join(format!("app-{:016x}.jsa", hasher.finish())),
            list,
            java,
            classpath: classpath.as_os_str().to_owned(),
        })
    }

    /// Options that make Java use the archive; empty until it has been built.
    pub fn options(&self) -> Vec<OsString> {
        if !self.path.is_file() {
            return Vec::new();
        }
        // Java's warnings would otherwise land on the channel the startup handshake uses.
        vec![option("-XX:SharedArchiveFile=", &self.path), "-Xlog:disable".into()]
    }

    /// Builds a missing archive. Dropping the future stops the Java doing it.
    pub async fn build_if_missing(self) -> Result<bool, String> {
        let partial = self.path.with_extension("partial");
        let failed = self.path.with_extension("failed");
        if self.path.is_file() || failed.exists() {
            return Ok(false);
        }
        tokio::time::sleep(BUILD_DELAY).await;
        let folder = self.path.parent().ok_or("no archive folder")?;
        fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        remove_old(folder);
        let mut command = Command::new(&self.java);
        // No console window, and only when the computer has nothing better to do.
        #[cfg(windows)]
        command.creation_flags(0x08000000 | 0x00000040); // CREATE_NO_WINDOW | IDLE_PRIORITY_CLASS
        let status = command
            .arg("-Xshare:dump")
            .arg("-Xmx2g")
            .arg(option("-XX:SharedArchiveFile=", &partial))
            .arg(option("-XX:SharedClassListFile=", &self.list))
            .arg("-cp")
            .arg(&self.classpath)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status()
            .await
            .map_err(|error| error.to_string())?;
        if !status.success() {
            // Do not spend the same work again at every launch.
            let _ = fs::write(&failed, status.to_string());
            return Err(format!("Java could not build the class archive: {status}"));
        }
        fs::rename(&partial, &self.path).map_err(|error| error.to_string())?;
        Ok(true)
    }
}

fn option(name: &str, path: &Path) -> OsString {
    let mut option = OsString::from(name);
    option.push(path);
    option
}

/// Archives for earlier versions and unfinished ones; each is about 80 MB.
fn remove_old(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let ours = path.extension().is_some_and(|extension| {
            extension == "jsa" || extension == "partial" || extension == "failed"
        });
        if !ours {
            continue;
        }
        // Java writes archives read-only, which Windows will not delete.
        if let Ok(meta) = entry.metadata() {
            let mut permissions = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = fs::set_permissions(&path, permissions);
        }
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_jar_gets_a_new_archive_and_the_old_one_is_removed() {
        let root = env::temp_dir().join(format!("nuvio-cds-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("runtime/bin")).unwrap();
        fs::create_dir_all(root.join("runtime/lib")).unwrap();
        fs::write(root.join("runtime/lib/modules"), "m").unwrap();
        fs::write(root.join("a.jar"), "a").unwrap();
        fs::write(root.join(CLASS_LIST), "java/lang/Object").unwrap();
        let cache = root.join("cache");
        let archive = || {
            Archive::new(&root, &root.join("runtime/bin/java"), &root.join("a.jar"), &cache).unwrap()
        };
        let first = archive();
        assert!(first.options().is_empty());
        fs::create_dir_all(&cache).unwrap();
        fs::write(&first.path, "old").unwrap();
        let mut permissions = fs::metadata(&first.path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&first.path, permissions).unwrap();
        assert_eq!(archive().options().len(), 2);
        fs::write(root.join("a.jar"), "changed").unwrap();
        assert!(archive().options().is_empty());
        remove_old(&cache);
        assert!(!first.path.exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
