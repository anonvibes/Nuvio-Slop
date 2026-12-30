//! Port of AsrModelFiles.kt: pinned models, the portable CPU ORT conversion and the upstream ONNX files.

pub struct Asset {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Ort,
    Onnx,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Ort => "ort",
            Format::Onnx => "onnx",
        }
    }
}

pub const TOKENS: &str = "tokens.txt";
const TOKENS_ASSET: Asset =
    Asset { name: TOKENS, size: 5_020, sha256: "0ef7d736bf4de3ef947292e4b119ef13f6808cd5f3aec225a843a7135ac1c2ce" };

pub const OPTIMIZED: [Asset; 4] = [
    Asset { name: "encoder.int8.ort", size: 72_881_256, sha256: "c35d7f458e9c0dd87e3d0b4399cc19c5345549d0b8bc9947aec902b82afb5bb2" },
    Asset { name: "decoder.int8.ort", size: 547_512, sha256: "ec8ef35b880d1dfaf665bd790ce80b416e5334a78d45527f2049ee30a65cd60b" },
    Asset { name: "joiner.int8.ort", size: 262_152, sha256: "e02f89cd9a95afc7d02bcadf466cc9003ca5b2b1fd88ee7e6ffd14c35e713639" },
    TOKENS_ASSET,
];

pub const LEGACY: [Asset; 4] = [
    Asset { name: "encoder.int8.onnx", size: 72_850_738, sha256: "d3eff4b1bd747bd781a47966795988539227d05638524b0313f26d3a166962d7" },
    Asset { name: "decoder.int8.onnx", size: 540_688, sha256: "2b0580feb757696fa929922670b7126aaee609630349a1809fd5a2aee926d56e" },
    Asset { name: "joiner.int8.onnx", size: 259_417, sha256: "80160e45cca71dd52f6b0a6d3d12be18126f5308b2d4ba03f001300fea377c64" },
    TOKENS_ASSET,
];

pub const DOWNLOAD_MB: i32 = 74;
pub const ONNX_VERSION: &str = "gigaspeech-2023-12-12";
pub const ORT_VERSION: &str = "gigaspeech-2023-12-12-ort-v1";
/// Where the ORT conversion is hosted, or None to use the upstream ONNX files only.
pub const ORT_DOWNLOAD: Option<&str> =
    Some("https://github.com/NuvioMedia/speech-models/releases/download/gigaspeech-2023-12-12-ort-v1/");
/// The upstream model repository, pinned to a commit.
pub const ONNX_DOWNLOAD: &str =
    "https://huggingface.co/k2-fsa/sherpa-onnx-zipformer-gigaspeech-2023-12-12/resolve/f7515a672ffb69232794aaaa44a0a360f7f25cd1/";

/// Upstream names of `LEGACY`, by local name.
pub fn onnx_upstream_name(name: &str) -> &str {
    match name {
        "encoder.int8.onnx" => "encoder-epoch-30-avg-1.int8.onnx",
        "decoder.int8.onnx" => "decoder-epoch-30-avg-1.int8.onnx",
        "joiner.int8.onnx" => "joiner-epoch-30-avg-1.int8.onnx",
        other => other,
    }
}

pub fn provider_settings(format: Format, low_memory: bool) -> Vec<&'static str> {
    let mut settings = Vec::new();
    if format == Format::Ort {
        settings.push("GraphOptimizationLevel=0");
        settings.push("SessionConfig.session.use_memory_mapped_ort_model=1");
        settings.push("SessionConfig.session.use_ort_model_bytes_for_initializers=1");
    }
    if low_memory {
        settings.push("EnableCpuMemArena=0");
    }
    settings
}
