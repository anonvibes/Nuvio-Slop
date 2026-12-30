//! AddonManifestParser.kt (stage 1: signatures). Kotlin `object AddonManifestParser` is stateless.
#![allow(dead_code, unused_variables)]

use super::addon_models::AddonManifest;

pub struct AddonManifestParser;

impl AddonManifestParser {
    pub fn parse(manifest_url: &str, payload: &str) -> anyhow::Result<AddonManifest> { todo!() }
}
