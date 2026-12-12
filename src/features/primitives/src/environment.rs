//! Write-only input for a workload save. Only the mapping belongs in the spec.
use serde::Deserialize;

#[derive(Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvironmentImport {
    pub name: String,
    #[serde(skip_serializing)]
    pub value: String,
    pub secret: bool,
    #[serde(default)]
    pub override_inherited: bool,
}

impl std::fmt::Debug for EnvironmentImport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnvironmentImport")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

pub fn validate_import(
    entries: &[EnvironmentImport],
    mappings: &[String],
) -> Result<(), &'static str> {
    if entries.len() > 100 || entries.iter().map(|e| e.value.len()).sum::<usize>() > 256 * 1024 {
        return Err("Import at most 100 assignments and 256 KiB at a time.");
    }
    let mut names = std::collections::BTreeSet::new();
    for entry in entries {
        let mut bytes = entry.name.bytes();
        if entry.name.len() > 128
            || !bytes
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            || !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || entry.value.contains('\0')
            || entry.value.len() > 65536
            || !names.insert(entry.name.to_ascii_lowercase())
        {
            return Err("Invalid or duplicate environment assignment.");
        }
        let mut targets = mappings.iter().filter(|s| {
            s.split('=')
                .next()
                .unwrap_or_default()
                .trim()
                .eq_ignore_ascii_case(&entry.name)
        });
        if targets.next() != Some(&entry.name) || targets.next().is_some() {
            return Err("Each imported key needs exactly one matching bare environment mapping.");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_require_unique_mappings_and_hide_values() {
        let item = EnvironmentImport {
            name: "TOKEN".into(),
            value: "sentinel".into(),
            secret: true,
            override_inherited: false,
        };
        assert!(!format!("{item:?}").contains("sentinel"));
        let items = std::slice::from_ref(&item);
        assert!(validate_import(items, &["TOKEN".into()]).is_ok());
        assert!(validate_import(items, &["TOKEN".into(), "token=old".into()]).is_err());
        assert!(validate_import(items, &["TOKEN=${OTHER}".into()]).is_err());
        assert!(validate_import(&[item.clone(), item], &["TOKEN".into()]).is_err());
    }
}
