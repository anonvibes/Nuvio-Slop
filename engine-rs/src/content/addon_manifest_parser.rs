//! AddonManifestParser.kt. Kotlin `object AddonManifestParser` is stateless.

use anyhow::{anyhow, bail};
use serde_json::{Map, Value};

use super::addon_models::{AddonBehaviorHints, AddonCatalog, AddonExtraProperty, AddonManifest, AddonResource};
use super::json::*;

pub struct AddonManifestParser;

impl AddonManifestParser {
    pub fn parse(manifest_url: &str, payload: &str) -> anyhow::Result<AddonManifest> {
        let root: Value = serde_json::from_str(payload)?;
        let root = root.as_object().ok_or_else(|| anyhow!("Element is not a JsonObject"))?;
        let default_types = strict_string_list(root, "types")?;
        let default_prefixes = strict_string_list(root, "idPrefixes")?;

        let id = required_string(root, "id")?;
        let name = required_string(root, "name")?;
        let description = optional_string(root, "description")?.unwrap_or_default();
        let version = required_string(root, "version")?;
        let logo_url = optional_string(root, "logo")?.map(|logo| resolve_against_manifest(&logo, manifest_url));
        Ok(AddonManifest {
            id,
            name,
            description,
            version,
            logo_url,
            resources: resources(root, &default_types, &default_prefixes)?,
            types: default_types.clone(),
            id_prefixes: default_prefixes,
            catalogs: catalogs(root)?,
            behavior_hints: behavior_hints(root)?,
            transport_url: manifest_url.to_string(),
        })
    }
}

fn resources(root: &Map<String, Value>, default_types: &[String], default_prefixes: &[String]) -> anyhow::Result<Vec<AddonResource>> {
    let mut out = Vec::new();
    for resource in array(root, "resources") {
        let parsed = match resource {
            Value::Object(obj) => {
                let types = strict_string_list(obj, "types")?;
                let prefixes = strict_string_list(obj, "idPrefixes")?;
                AddonResource {
                    name: required_string(obj, "name")?,
                    types: if types.is_empty() { default_types.to_vec() } else { types },
                    id_prefixes: if prefixes.is_empty() { default_prefixes.to_vec() } else { prefixes },
                }
            }
            Value::Array(_) => bail!("Element is not a JsonObject"),
            primitive => AddonResource {
                name: content(primitive).unwrap_or_default(),
                types: default_types.to_vec(),
                id_prefixes: default_prefixes.to_vec(),
            },
        };
        if !parsed.name.trim().is_empty() {
            out.push(parsed);
        }
    }
    Ok(out)
}

fn catalogs(root: &Map<String, Value>) -> anyhow::Result<Vec<AddonCatalog>> {
    let mut out = Vec::new();
    for element in array(root, "catalogs") {
        let catalog = element.as_object().ok_or_else(|| anyhow!("Element is not a JsonObject"))?;
        let type_ = required_string(catalog, "type")?;
        let id = required_string(catalog, "id")?;
        let name = optional_string(catalog, "name")?.unwrap_or_default();
        let name = if name.trim().is_empty() { id.clone() } else { name };
        let mut extra = Vec::new();
        for entry in array(catalog, "extra") {
            let obj = entry.as_object().ok_or_else(|| anyhow!("Element is not a JsonObject"))?;
            let Some(extra_name) = optional_string(obj, "name")?.filter(|n| !n.trim().is_empty()) else { continue };
            extra.push(AddonExtraProperty {
                name: extra_name,
                is_required: strict_bool(obj, "isRequired")?,
                options: strict_string_list(obj, "options")?,
                options_limit: optional_string(obj, "optionsLimit")?.and_then(|v| v.parse().ok()),
                // String or number content of a primitive field. Booleans, null and non-primitives give null.
                default_value: obj
                    .get("default")
                    .filter(|v| v.is_string() || boolean_value(v).is_none())
                    .and_then(content)
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty()),
            });
        }
        let extra_required = array(catalog, "extraRequired")
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|v| !v.trim().is_empty())
            .map(str::to_string)
            .collect();
        out.push(AddonCatalog {
            type_,
            id,
            name,
            extra,
            extra_required,
            show_in_home: catalog.get("showInHome").and_then(boolean_value),
        });
    }
    Ok(out)
}

fn behavior_hints(root: &Map<String, Value>) -> anyhow::Result<AddonBehaviorHints> {
    let Some(value) = root.get("behaviorHints") else { return Ok(AddonBehaviorHints::default()) };
    // Kotlin `?.jsonObject` throws for anything that is not an object, explicit null included.
    let hints = value.as_object().ok_or_else(|| anyhow!("Element is not a JsonObject"))?;
    Ok(AddonBehaviorHints {
        configurable: strict_bool(hints, "configurable")?,
        configuration_required: strict_bool(hints, "configurationRequired")?,
        adult: strict_bool(hints, "adult")?,
        p2p: strict_bool(hints, "p2p")?,
    })
}

/// Kotlin `this[name]?.jsonPrimitive?.contentOrNull`: throws for objects and arrays.
fn optional_string(obj: &Map<String, Value>, name: &str) -> anyhow::Result<Option<String>> {
    match obj.get(name) {
        None => Ok(None),
        Some(Value::Object(_) | Value::Array(_)) => bail!("Element is not a JsonPrimitive"),
        Some(value) => Ok(content(value)),
    }
}

fn required_string(obj: &Map<String, Value>, name: &str) -> anyhow::Result<String> {
    optional_string(obj, name)?
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| anyhow!("Manifest missing \"{name}\""))
}

fn strict_string_list(obj: &Map<String, Value>, name: &str) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    for element in array(obj, name) {
        if element.is_object() || element.is_array() {
            bail!("Element is not a JsonPrimitive");
        }
        if let Some(value) = content(element).filter(|v| !v.trim().is_empty()) {
            out.push(value);
        }
    }
    Ok(out)
}

fn strict_bool(obj: &Map<String, Value>, name: &str) -> anyhow::Result<bool> {
    match obj.get(name) {
        Some(Value::Object(_) | Value::Array(_)) => bail!("Element is not a JsonPrimitive"),
        value => Ok(value.and_then(boolean_value) == Some(true)),
    }
}

fn resolve_against_manifest(value: &str, manifest_url: &str) -> String {
    if value.starts_with("http://") || value.starts_with("https://") || value.starts_with("data:") {
        return value.to_string();
    }
    if value.starts_with("//") {
        return format!("https:{value}");
    }
    let path = manifest_url.split('?').next().unwrap_or("");
    let base = path.rsplit_once('/').map(|(base, _)| base).unwrap_or("");
    if value.starts_with('/') {
        let scheme_and_host = match base.split_once("://") {
            Some((scheme, rest)) => format!("{scheme}://{}", rest.split('/').next().unwrap_or("")),
            None => base.to_string(),
        };
        format!("{scheme_and_host}{value}")
    } else {
        format!("{base}/{value}")
    }
}
