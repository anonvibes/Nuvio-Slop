//! Class data sharing: an archive of Java's loaded startup classes, so later launches skip that work.
//! Java 17 only accepts an archive for the exact folder it was built in, so it cannot ship in the
//! download. It is built on the user's computer, quietly, after a launch that did not have one.
//! Java starts normally if the archive is missing or out of date. It only notices damage inside the file
//! when told to verify it: without that it can exit or hang at startup. If Java still cannot start with
//! an archive, the archive is deleted and Java is started once more without it.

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
/// After this many failures no archive is built until the last one is this old.
const FAILURE_LIMIT: u32 = 3;
const FAILURE_MEMORY: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub struct Archive {
    path: PathBuf,
    list: PathBuf,
    java: PathBuf,
    classpath: OsString,
}

impl Archive {
    /// `None` when this runtime has no class list, or the files cannot be read.
    /// Also on a translocated macOS app: it runs from a new folder each time, so an archive is never reused.
    pub fn new(runtime_dir: &Path, java: &Path, classpath: &Path, cache_dir: &Path) -> Option<Self> {
        if runtime_dir.to_string_lossy().contains("/AppTranslocation/") {
            return None;
        }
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
        vec![
            option("-XX:SharedArchiveFile=", &self.path),
            // Checksums the file first, so that a damaged one is ignored.
            "-XX:+VerifySharedSpaces".into(),
            "-Xlog:disable".into(),
        ]
    }

    /// For an archive Java could not start with: deletes it and counts a failure.
    /// `true` when there was one and it is gone.
    pub fn discard(&self) -> bool {
        if !self.path.is_file() || !remove(&self.path) {
            return false;
        }
        self.count_failure();
        true
    }

    /// Where the failures of this archive are counted.
    fn failure_marker(&self) -> PathBuf {
        self.path.with_extension("failed")
    }

    fn recent_failures(&self) -> u32 {
        let marker = self.failure_marker();
        let recent = fs::metadata(&marker)
            .and_then(|meta| meta.modified())
            .ok()
            // A time in the future (the clock was set back) counts as recent.
            .is_some_and(|time| time.elapsed().map_or(true, |age| age < FAILURE_MEMORY));
        if !recent {
            return 0;
        }
        let count = fs::read_to_string(marker).ok();
        count.and_then(|text| text.trim().parse().ok()).unwrap_or(0)
    }

    fn count_failure(&self) {
        let count = self.recent_failures() + 1;
        let _ = fs::write(self.failure_marker(), count.to_string());
    }

    /// Builds a missing archive. Dropping the future stops the Java doing it.
    pub async fn build_if_missing(self) -> Result<bool, String> {
        let partial = self.path.with_extension("partial");
        // Do not spend the same work again at every launch.
        if self.path.is_file() || self.recent_failures() >= FAILURE_LIMIT {
            return Ok(false);
        }
        tokio::time::sleep(BUILD_DELAY).await;
        let folder = self.path.parent().ok_or("no archive folder")?;
        fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        remove_old(folder, &self.failure_marker());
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
            self.count_failure();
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
fn remove_old(folder: &Path, keep: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let ours = path.extension().is_some_and(|extension| {
            extension == "jsa" || extension == "partial" || extension == "failed"
        });
        if ours && path != keep {
            remove(&path);
        }
    }
}

fn remove(path: &Path) -> bool {
    // Java writes archives read-only, which Windows will not delete.
    if let Ok(meta) = fs::metadata(path) {
        let mut permissions = meta.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
    fs::remove_file(path).is_ok()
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
        assert_eq!(archive().options().len(), 3);
        fs::write(root.join("a.jar"), "changed").unwrap();
        assert!(archive().options().is_empty());
        remove_old(&cache, &archive().failure_marker());
        assert!(!first.path.exists());

        // An archive Java cannot start with is deleted and counted, a few times over.
        let current = archive();
        assert!(!current.discard());
        for failure in 1..=FAILURE_LIMIT {
            fs::write(&current.path, "damaged").unwrap();
            assert!(current.discard());
            assert!(current.options().is_empty());
            remove_old(&cache, &current.failure_marker());
            assert_eq!(current.recent_failures(), failure);
        }
        // Old failures are forgotten.
        let long_ago = std::time::SystemTime::now() - FAILURE_MEMORY;
        let marker = fs::File::options().write(true).open(current.failure_marker()).unwrap();
        marker.set_modified(long_ago).unwrap();
        drop(marker);
        assert_eq!(current.recent_failures(), 0);
        fs::remove_dir_all(&root).unwrap();
    }
}
