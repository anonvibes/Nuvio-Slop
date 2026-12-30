//! Port of `StartupMarks.kt`: one diagnostics line per startup step with the time since process start.
//! Names only: never URLs, account data or messages.

use std::collections::HashSet;
use std::sync::OnceLock;

use parking_lot::Mutex;

/// Kotlin `processStart`. Kotlin reads the OS process start time; std offers no portable way, so the
/// first use in the process stands in for it (the foundation's `main` marks "main" first thing).
fn process_start() -> i64 {
    static START: OnceLock<i64> = OnceLock::new();
    *START.get_or_init(crate::core::time::now_millis)
}

fn seen() -> &'static Mutex<HashSet<String>> {
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SEEN.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Kotlin `StartupMarks.mark(name)`: `[startup-mark] <name> +<ms>ms` on stderr.
pub fn mark(name: &str) {
    let start = process_start();
    eprintln!("[startup-mark] {name} +{}ms", crate::core::time::now_millis() - start);
}

/// Kotlin `StartupMarks.once(name)`: marks a step only the first time in this process.
pub fn once(name: &str) {
    let first = seen().lock().insert(name.to_string());
    if first {
        mark(name);
    }
}
