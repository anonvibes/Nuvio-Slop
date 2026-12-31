//! Child process entry point. The one-time bearer secret arrives on stdin, never argv.

use std::io::BufRead;

use nuvio_engine::{app::App, core, runtime::startup_marks};

fn main() {
    startup_marks::mark("main");
    let mut token = String::new();
    let _ = std::io::stdin().lock().read_line(&mut token);
    let token = token.trim().to_string();
    if token.is_empty() {
        eprintln!("Nuvio bridge failed to start: Missing bridge token on stdin");
        std::process::exit(2);
    }
    if token.len() < 32 {
        eprintln!("Nuvio bridge failed to start: Bridge token must contain at least 32 characters");
        std::process::exit(2);
    }
    core::log::add_secret(&token);
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
    runtime.block_on(async move {
        let core = match core::Core::from_env() {
            Ok(core) => core,
            Err(error) => {
                eprintln!("Nuvio bridge failed to start: {}", core::log::redact(&error.to_string()));
                std::process::exit(2);
            }
        };
        let app = App::new(core.clone());
        app.register_all();
        match core.bridge.start(&token).await {
            Ok(port) => {
                startup_marks::mark("ready");
                // Field order matches the Kotlin handshake.
                println!("NUVIO_BRIDGE_READY {{\"protocol\":1,\"port\":{port},\"token\":\"{token}\"}}");
                use std::io::Write;
                let _ = std::io::stdout().flush();
            }
            Err(error) => {
                eprintln!("Nuvio bridge failed to start: {}", core::log::redact(&error.to_string()));
                std::process::exit(2);
            }
        }
        // Stands in for Kotlin's shutdown hook; "app.shutdown" stops the runtime itself.
        tokio::select! {
            _ = core.bridge.wait_for_shutdown() => {}
            _ = terminated() => app.runtime.desktop_bridge_runtime.stop(&app).await,
        }
        core.bridge.stop().await;
    });
    std::process::exit(0);
}

/// Returns when the process is asked to end: Ctrl+C, or SIGTERM on macOS.
async fn terminated() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}
