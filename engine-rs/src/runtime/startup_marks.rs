//! Port of `StartupMarks.kt`: one diagnostics line per startup step with the time since process start.
//! Names only: never URLs, account data or messages.

/// Kotlin `StartupMarks.mark(name)`: `[startup-mark] <name> +<ms>ms` on stderr.
pub fn mark(name: &str) {
    let _ = name;
    todo!()
}

/// Kotlin `StartupMarks.once(name)`: marks a step only the first time in this process.
pub fn once(name: &str) {
    let _ = name;
    todo!()
}
