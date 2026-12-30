//! Port of DesktopAsrModel.kt: downloads, verifies and removes the on-device speech model in
//! `<storage root>/audiosync/asr`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::asr::asr_model_files::{self as files, Asset, Format};
use super::desktop_speech_recognizer::RecognizerFiles;
use super::subtitle_sync_status::{SpeechModelActions, SpeechModelState};
use crate::core::Core;

const TAG: &str = "NuvioAsrModel";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const READ_TIMEOUT: Duration = Duration::from_secs(30);

struct Model {
    core: Arc<Core>,
    downloading: AtomicBool,
    cancel_requested: AtomicBool,
}

/// Kotlin `object DesktopAsrModel` (held as `app.audiosync.desktop_asr_model`).
pub struct DesktopAsrModel {
    model: Arc<Model>,
}

impl DesktopAsrModel {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            model: Arc::new(Model {
                core,
                downloading: AtomicBool::new(false),
                cancel_requested: AtomicBool::new(false),
            }),
        }
    }

    pub fn initialize(&self) {
        let actions = Arc::new(Actions { model: self.model.clone() });
        self.model.core.app().audiosync.subtitle_sync_status.set_model_actions(Some(actions));
        self.model.publish(0.0, None);
    }

    pub fn is_ready(&self) -> bool {
        self.model.ready_directory().is_some()
    }

    pub fn recognizer_files(&self) -> Option<RecognizerFiles> {
        let (directory, format) = self.model.ready_directory()?;
        let path = |name: String| directory.join(name).to_string_lossy().into_owned();
        Some(RecognizerFiles {
            encoder: path(format!("encoder.int8.{}", format.extension())),
            decoder: path(format!("decoder.int8.{}", format.extension())),
            joiner: path(format!("joiner.int8.{}", format.extension())),
            tokens: path(files::TOKENS.to_string()),
            provider: provider(&directory, format),
        })
    }
}

struct Actions {
    model: Arc<Model>,
}

impl SpeechModelActions for Actions {
    fn download(&self) {
        let model = &self.model;
        // Marked as downloading here, so a cancel that follows at once is not lost.
        if model.ready_directory().is_some() {
            model.publish(0.0, None);
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        // A second click leaves the running download and its progress alone.
        if model.downloading.swap(true, Ordering::SeqCst) {
            return;
        }
        model.cancel_requested.store(false, Ordering::SeqCst);
        model.publish(0.0, None);
        let model = model.clone();
        runtime.spawn(async move { model.download_model().await });
    }

    fn cancel(&self) {
        if self.model.downloading.load(Ordering::SeqCst) {
            self.model.cancel_requested.store(true, Ordering::SeqCst);
        }
    }

    fn delete(&self) {
        if self.model.downloading.load(Ordering::SeqCst) {
            return;
        }
        let _ = std::fs::remove_dir_all(self.model.ort_directory());
        let _ = std::fs::remove_dir_all(self.model.onnx_directory());
        self.model.publish(0.0, None);
    }
}

fn is_complete(directory: &Path, assets: &[Asset]) -> bool {
    assets.iter().all(|asset| {
        std::fs::metadata(directory.join(asset.name)).is_ok_and(|m| m.is_file() && m.len() == asset.size)
    })
}

fn provider(directory: &Path, format: Format) -> String {
    let settings = files::provider_settings(format, false);
    if settings.is_empty() {
        return "cpu".to_string();
    }
    let config = directory.join("cpu.conf");
    let text = format!("{}\n", settings.join("\n"));
    if std::fs::read_to_string(&config).ok().as_deref() != Some(text.as_str()) {
        if let Err(error) = std::fs::write(&config, &text) {
            crate::core::log::line(TAG, &format!("could not write the provider settings: {error}"));
            return "cpu".to_string();
        }
    }
    format!("cpu:{}", config.to_string_lossy())
}

impl Model {
    fn base_directory(&self) -> PathBuf {
        self.core.storage.root_dir().join("audiosync").join("asr")
    }

    fn ort_directory(&self) -> PathBuf {
        self.base_directory().join(files::ORT_VERSION)
    }

    fn onnx_directory(&self) -> PathBuf {
        self.base_directory().join(files::ONNX_VERSION)
    }

    fn ready_directory(&self) -> Option<(PathBuf, Format)> {
        let ort = self.ort_directory();
        if is_complete(&ort, &files::OPTIMIZED) {
            return Some((ort, Format::Ort));
        }
        let onnx = self.onnx_directory();
        if is_complete(&onnx, &files::LEGACY) {
            return Some((onnx, Format::Onnx));
        }
        None
    }

    fn publish(&self, progress: f32, error: Option<String>) {
        self.core.app().audiosync.subtitle_sync_status.publish_speech_model(SpeechModelState {
            supported: true,
            size_mb: files::DOWNLOAD_MB,
            downloaded: self.ready_directory().is_some(),
            downloading: self.downloading.load(Ordering::SeqCst),
            progress,
            error,
        });
    }

    fn cancelled(&self) -> bool {
        self.cancel_requested.load(Ordering::SeqCst)
    }

    async fn download_model(&self) {
        let mut error = self.download_either().await;
        if self.cancelled() && self.ready_directory().is_none() {
            let _ = std::fs::remove_dir_all(self.ort_directory());
            let _ = std::fs::remove_dir_all(self.onnx_directory());
            error = None;
        }
        self.downloading.store(false, Ordering::SeqCst);
        self.publish(0.0, error);
    }

    /// The optimized files first, then the upstream ones. None on success (or cancel).
    async fn download_either(&self) -> Option<String> {
        let ort_failure = match files::ORT_DOWNLOAD {
            Some(host) => {
                let failure = self
                    .download_all(&self.ort_directory(), &files::OPTIMIZED, &|name| format!("{host}{name}"))
                    .await?;
                crate::core::log::line(TAG, &format!("optimized speech model not downloaded ({failure})"));
                Some(failure)
            }
            None => None,
        };
        if self.cancelled() {
            return None;
        }
        let onnx_failure = self
            .download_all(&self.onnx_directory(), &files::LEGACY, &|name| {
                format!("{}{}", files::ONNX_DOWNLOAD, files::onnx_upstream_name(name))
            })
            .await?;
        Some(ort_failure.into_iter().chain([onnx_failure]).collect::<Vec<_>>().join("; "))
    }

    async fn download_all(
        &self,
        directory: &Path,
        assets: &[Asset],
        url: &(dyn Fn(&str) -> String + Send + Sync),
    ) -> Option<String> {
        if std::fs::create_dir_all(directory).is_err() {
            return Some("could not create model directory".to_string());
        }
        let total_bytes = assets.iter().map(|a| a.size).sum::<u64>().max(1);
        let mut done_bytes = 0u64;
        for asset in assets {
            if self.cancelled() {
                return Some("cancelled".to_string());
            }
            let complete =
                std::fs::metadata(directory.join(asset.name)).is_ok_and(|m| m.is_file() && m.len() == asset.size);
            if !complete {
                let base = done_bytes;
                let report = |bytes: u64| {
                    let progress = ((base + bytes) as f32 / total_bytes as f32).clamp(0.0, 1.0);
                    self.publish(progress, None);
                };
                if let Some(failure) = self.fetch(&url(asset.name), directory, asset, &report).await {
                    return Some(failure);
                }
            }
            done_bytes += asset.size;
        }
        (!is_complete(directory, assets)).then(|| "downloaded files are incomplete".to_string())
    }

    async fn fetch(
        &self,
        url: &str,
        directory: &Path,
        asset: &Asset,
        on_bytes: &(dyn Fn(u64) + Send + Sync),
    ) -> Option<String> {
        let mut location = match url::Url::parse(url) {
            Ok(location) => location,
            Err(error) => return Some(error.to_string()),
        };
        let mut redirects = 0;
        let response = loop {
            let request = self.core.http.raw().get(location.clone()).timeout(Duration::from_secs(24 * 3600));
            let response = match tokio::time::timeout(CONNECT_TIMEOUT + READ_TIMEOUT, request.send()).await {
                Ok(Ok(response)) => response,
                Ok(Err(error)) => {
                    crate::core::log::line(TAG, "model download failed");
                    return Some(error.without_url().to_string());
                }
                Err(_) => return Some("timed out".to_string()),
            };
            if !response.status().is_redirection() {
                break response;
            }
            redirects += 1;
            if redirects > 5 {
                return Some("too many redirects".to_string());
            }
            let Some(next) = response.headers().get("Location").and_then(|v| v.to_str().ok()) else {
                return Some("missing redirect location".to_string());
            };
            location = match location.join(next) {
                Ok(next) => next,
                Err(error) => return Some(error.to_string()),
            };
        };
        let status = response.status().as_u16();
        if status != 200 {
            crate::core::log::line(TAG, &format!("model download HTTP {status}"));
            return Some(format!("HTTP {status}"));
        }
        self.save_verified(response, directory, asset, on_bytes).await.err().map(|error| {
            crate::core::log::line(TAG, &format!("model download failed: {error}"));
            error.to_string()
        })
    }

    async fn save_verified(
        &self,
        mut response: reqwest::Response,
        directory: &Path,
        asset: &Asset,
        on_bytes: &(dyn Fn(u64) + Send + Sync),
    ) -> anyhow::Result<()> {
        let target = directory.join(asset.name);
        let partial = directory.join(format!("{}.part", asset.name));
        let saved = async {
            let mut digest = Sha256::new();
            let mut written = 0u64;
            let mut last_report = 0u64;
            let mut output = std::fs::File::create(&partial)?;
            loop {
                let chunk = tokio::time::timeout(READ_TIMEOUT, response.chunk())
                    .await
                    .map_err(|_| anyhow::anyhow!("timed out"))?
                    .map_err(|e| anyhow::anyhow!(e.without_url().to_string()))?;
                let Some(chunk) = chunk else { break };
                if self.cancelled() {
                    anyhow::bail!("cancelled");
                }
                written += chunk.len() as u64;
                if written > asset.size {
                    anyhow::bail!("Model file exceeds expected size");
                }
                digest.update(&chunk);
                output.write_all(&chunk)?;
                if written - last_report >= 512 * 1024 {
                    last_report = written;
                    on_bytes(written);
                }
            }
            drop(output);
            if written != asset.size {
                anyhow::bail!("Model file size {written} != {}", asset.size);
            }
            if hex::encode(digest.finalize()) != asset.sha256 {
                anyhow::bail!("Model file checksum mismatch");
            }
            let _ = std::fs::remove_file(&target);
            std::fs::rename(&partial, &target).map_err(|_| anyhow::anyhow!("Could not save model file"))?;
            on_bytes(written);
            Ok(())
        }
        .await;
        let _ = std::fs::remove_file(&partial);
        saved
    }
}
