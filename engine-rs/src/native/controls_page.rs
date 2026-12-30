//! The player's HTML controls page (NativePlayerBridge.exportControlsPageAssets): the same files from
//! composeApp's resources, written once per content version under `<cache>/player-ui/<hash>/`, and the
//! file:// URL of controls.html that the native player loads into WebView2.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

macro_rules! player_ui {
    ($name:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../composeApp/src/desktopMain/resources/player-ui/", $name))
            as &[u8]
    };
}

macro_rules! font {
    ($name:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../composeApp/src/commonMain/composeResources/font/", $name))
            as &[u8]
    };
}

const FONT_FACES: &str = r#"@font-face {
  font-family: "Nuvio JetBrains Sans";
  src: url("fonts/jetbrains_sans_regular.ttf") format("truetype");
  font-weight: 400;
  font-style: normal;
  font-display: block;
}
@font-face {
  font-family: "Nuvio JetBrains Sans";
  src: url("fonts/jetbrains_sans_semibold.ttf") format("truetype");
  font-weight: 600;
  font-style: normal;
  font-display: block;
}
@font-face {
  font-family: "Nuvio JetBrains Sans";
  src: url("fonts/jetbrains_sans_bold.ttf") format("truetype");
  font-weight: 700 900;
  font-style: normal;
  font-display: block;
}"#;

/// Every file of the page, in the Kotlin order.
pub fn files() -> Vec<(&'static str, Vec<u8>)> {
    let css = String::from_utf8_lossy(player_ui!("controls.css"))
        .replace("/* __NUVIO_PLAYER_FONT_FACES__ */", FONT_FACES)
        .into_bytes();
    vec![
        ("controls.html", player_ui!("controls.html").to_vec()),
        ("controls.css", css),
        ("controls.js", player_ui!("controls.js").to_vec()),
        ("presentation.js", player_ui!("presentation.js").to_vec()),
        ("party.css", player_ui!("party.css").to_vec()),
        ("party.js", player_ui!("party.js").to_vec()),
        ("seek-preview.js", player_ui!("seek-preview.js").to_vec()),
        ("gamepad.js", player_ui!("gamepad.js").to_vec()),
        ("loading-indicator.js", player_ui!("loading-indicator.js").to_vec()),
        ("fonts/jetbrains_sans_regular.ttf", font!("jetbrains_sans_regular.ttf").to_vec()),
        ("fonts/jetbrains_sans_semibold.ttf", font!("jetbrains_sans_semibold.ttf").to_vec()),
        ("fonts/jetbrains_sans_bold.ttf", font!("jetbrains_sans_bold.ttf").to_vec()),
    ]
}

/// Writes the page under `cache_dir` (only files whose bytes changed) and returns controls.html's file URL.
pub fn export(cache_dir: &Path) -> std::io::Result<String> {
    let files = files();
    let mut hasher = Sha256::new();
    for (name, bytes) in &files {
        hasher.update(name.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    let version = hex::encode(&hasher.finalize()[..8]);
    let root: PathBuf = cache_dir.join("player-ui").join(version);
    for (name, bytes) in &files {
        let target = root.join(name);
        if std::fs::read(&target).map(|existing| &existing == bytes).unwrap_or(false) {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let pending = target.with_extension("pending");
        std::fs::write(&pending, bytes)?;
        std::fs::rename(&pending, &target)?;
    }
    let page = root.join("controls.html");
    url::Url::from_file_path(&page)
        .map(|url| url.to_string())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "controls page path is not absolute"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn exports_a_file_url() {
        let dir = tempfile::tempdir().unwrap();
        let url = super::export(dir.path()).unwrap();
        assert!(url.starts_with("file:///"), "{url}");
        assert!(url.ends_with("/controls.html"));
        // Second export reuses the same folder.
        assert_eq!(super::export(dir.path()).unwrap(), url);
    }
}
