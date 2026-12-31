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

/// Kotlin `ProfileAddonImportTest`.
#[cfg(test)]
mod tests {
    use super::*;

    fn row(url: &str, name: &str, enabled: bool, sort_order: i32) -> AddonRow {
        AddonRow { url: url.to_string(), name: Some(name.to_string()), enabled, sort_order }
    }
    fn urls(rows: &[AddonRow]) -> Vec<&str> { rows.iter().map(|r| r.url.as_str()).collect() }

    #[test]
    fn keeps_target_settings_and_appends_only_new_addons_in_order() {
        let existing = [row("https://two/manifest.json", "My disabled addon", false, 9), row("https://one/manifest.json", "My first addon", true, 2)];
        let imported = [
            row("https://four/manifest.json", "Fourth", true, 8),
            row("https://two/manifest.json", "Source rename", true, 0),
            row("https://three/manifest.json", "Third", false, 3),
        ];
        let merged = merge_profile_addon_import(&existing, &imported);
        assert_eq!(urls(&merged), ["https://one/manifest.json", "https://two/manifest.json", "https://three/manifest.json", "https://four/manifest.json"]);
        assert_eq!(merged[1].name.as_deref(), Some("My disabled addon"));
        assert!(!merged[1].enabled);
        assert!(!merged[2].enabled);
        assert_eq!(merged.iter().map(|r| r.sort_order).collect::<Vec<_>>(), [0, 1, 2, 3]);
    }

    #[test]
    fn repeated_imports_change_nothing_and_urls_are_normalized() {
        let existing = [row("https://one/manifest.json", "One", true, 0)];
        let imported = [row("https://two/manifest.json", "Two", true, 0)];
        let once = merge_profile_addon_import(&existing, &imported);
        let twice: Vec<AddonRow> = imported.iter().chain(imported.iter()).cloned().collect();
        assert_eq!(merge_profile_addon_import(&once, &twice), once);
        assert_eq!(merge_profile_addon_import(&existing, &[]), existing);

        let merged = merge_profile_addon_import(
            &[row("https://one", "Keep", false, 0)],
            &[row("https://one/manifest.json", "Duplicate", true, 0), row("https://one/config/manifest.json", "Configured", true, 1)],
        );
        assert_eq!(urls(&merged), ["https://one/manifest.json", "https://one/config/manifest.json"]);
        assert_eq!(merged[0].name.as_deref(), Some("Keep"));
    }
}
