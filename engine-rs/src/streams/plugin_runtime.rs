//! Port of plugins/runtime/* (PluginRuntime, JsRuntime, JsBindings, HostModule, HostFunctions, CryptoBridge,
//! DomBridge, FetchBridge, UrlBridge) and PluginCrypto/PluginPlatform.desktop.
//! The JS engine choice is stage 2 (Kotlin used QuickJS); only the call surface others use is here.
use std::collections::BTreeMap;
use super::plugin_models::PluginRuntimeResult;

/// Kotlin `object PluginRuntime`.
pub struct PluginRuntime;
impl PluginRuntime {
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_plugin(
        _code: &str,
        _tmdb_id: &str,
        _media_type: &str,
        _season: Option<i32>,
        _episode: Option<i32>,
        _scraper_id: &str,
        _scraper_settings: &BTreeMap<String, serde_json::Value>,
    ) -> anyhow::Result<Vec<PluginRuntimeResult>> { todo!() }
}

/// Kotlin `HostModule` (registers host functions into the JS context); stage 2.
pub struct HostModule;
/// Kotlin `HostFunctions`; stage 2.
pub struct HostFunctions;
/// Kotlin `FetchBridge` (plugin `fetch`, uses core.http); stage 2.
pub struct FetchBridge;
/// Kotlin `UrlBridge`; stage 2.
pub struct UrlBridge;
/// Kotlin `DomBridge` (cheerio-like HTML parsing); stage 2.
pub struct DomBridge;
/// Kotlin `CryptoBridge`; stage 2.
pub struct CryptoBridge;
/// Kotlin `JsRuntime` / `JsBindings`; stage 2.
pub struct JsRuntime;
pub struct JsBindings;

// Kotlin PluginCrypto.desktop.kt top-level functions.
pub fn plugin_digest(_algorithm: &str, _data: &[u8]) -> Vec<u8> { todo!() }
pub fn plugin_digest_hex(_algorithm: &str, _data: &str) -> String { todo!() }
pub fn plugin_hmac(_algorithm: &str, _key: &[u8], _data: &[u8]) -> Vec<u8> { todo!() }
pub fn plugin_hmac_hex(_algorithm: &str, _key: &str, _data: &str) -> String { todo!() }
pub fn plugin_aes_encrypt(_mode: &str, _key: &[u8], _iv: Option<&[u8]>, _data: &[u8]) -> anyhow::Result<Vec<u8>> { todo!() }
pub fn plugin_aes_decrypt(_mode: &str, _key: &[u8], _iv: Option<&[u8]>, _data: &[u8]) -> anyhow::Result<Vec<u8>> { todo!() }
pub fn plugin_pbkdf(_password: &[u8], _salt: &[u8], _iterations: u32, _key_len: usize, _hash: &str) -> Vec<u8> { todo!() }
pub fn plugin_get_random_values(_len: usize) -> Vec<u8> { todo!() }
pub fn plugin_hex_to_byte_array(_hex: &str) -> Vec<u8> { todo!() }
pub fn plugin_hex_to_utf(_hex: &str) -> String { todo!() }
pub fn plugin_utf(_bytes: &[u8]) -> String { String::from_utf8_lossy(_bytes).into_owned() }
pub fn plugin_base(_mode: &str, _data: &[u8]) -> String { todo!() }
pub fn plugin_sign(_algorithm: &str, _key: &[u8], _data: &[u8]) -> anyhow::Result<Vec<u8>> { todo!() }
pub fn plugin_verify(_algorithm: &str, _key: &[u8], _data: &[u8], _signature: &[u8]) -> anyhow::Result<bool> { todo!() }
