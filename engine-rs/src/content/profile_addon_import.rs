//! ProfileAddonImport.kt (stage 1: signatures).


use super::addon_models::AddonRow;

pub fn merge_profile_addon_import(existing: &[AddonRow], imported: &[AddonRow]) -> Vec<AddonRow> {
    let mut first = existing.to_vec();
    first.sort_by_key(|r| r.sort_order);
    let mut second = imported.to_vec();
    second.sort_by_key(|r| r.sort_order);
    let mut seen = std::collections::HashSet::new();
    first
        .into_iter()
        .chain(second)
        .map(|r| AddonRow { url: super::addon_models::ensure_manifest_suffix(&r.url), ..r })
        .filter(|r| seen.insert(r.url.clone()))
        .enumerate()
        .map(|(index, r)| AddonRow { sort_order: index as i32, ..r })
        .collect()
}
