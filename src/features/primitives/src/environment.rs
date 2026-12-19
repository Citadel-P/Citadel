//! Deployment and Swarm Service environment assignments and explicit binding imports.
use serde::Deserialize;

#[derive(Clone, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnvironmentImport {
    pub name: String,
    #[serde(skip_serializing)]
    pub value: String,
    pub secret: bool,
    #[serde(default)]
    pub inherited_revision: Option<String>,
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
        if entry.name.len() > 128
            || !valid_name(&entry.name)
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

pub fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

// Use the same scan for lookup and rendering. Never interpret a substituted value as input.
fn expand<'a>(
    entries: &[String],
    mut resolve: impl FnMut(&str, bool) -> Result<&'a str, String>,
) -> Result<Vec<String>, String> {
    let mut output = Vec::new();
    for (index, line) in entries.iter().enumerate() {
        let line = line.trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let number = index + 1;
        let Some((key, mut rest)) = line.split_once('=') else {
            let name = line.trim_end();
            if !valid_name(name) {
                return Err(format!("Invalid environment key on line {number}."));
            }
            output.push(format!("{name}={}", resolve(name, true)?));
            continue;
        };
        let key = key.trim_end();
        if key.is_empty() || key.contains("${") {
            return Err(format!("Invalid environment key on line {number}."));
        }
        let mut assignment = format!("{key}=");
        while let Some((prefix, tail)) = rest.split_once("${") {
            assignment.push_str(prefix);
            if prefix.ends_with('$') {
                assignment.push('{');
                rest = tail;
                continue;
            }
            let Some((name, suffix)) = tail.split_once('}').filter(|(name, _)| valid_name(name))
            else {
                return Err(format!(
                    "Invalid binding reference on environment line {number}. Use ${{NAME}}."
                ));
            };
            assignment.push_str(resolve(name, false)?);
            rest = suffix;
        }
        assignment.push_str(rest);
        output.push(assignment);
    }
    Ok(output)
}

pub fn referenced_names(entries: &[String]) -> Result<Vec<String>, String> {
    let mut names = Vec::<String>::new();
    expand(entries, |name, _| {
        if !names.iter().any(|key| key.eq_ignore_ascii_case(name)) {
            names.push(name.to_owned());
        }
        Ok("")
    })?;
    Ok(names)
}

pub fn render<'a>(
    entries: &[String],
    bindings: impl Iterator<Item = (&'a str, &'a str)> + Clone,
) -> Result<Vec<String>, String> {
    expand(entries, |name, shorthand| {
        bindings.clone()
            .find(|(key, _)| *key == name || shorthand && key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
            .ok_or_else(|| format!("Missing environment binding '{name}'. Check the spelling or add it in Bindings."))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_preserves_literals_and_expands_only_explicit_references_once() {
        let entries = [
            "# ${NOT_USED}",
            "",
            "APP_NAME=Citadel",
            "EMPTY=",
            "TEXT=one=two # three ",
            "LOG_LEVEL=${LOG_LEVEL}",
            "URL=${HOST}:${PORT}",
            "ESC=$${UNBOUND}",
            "token",
        ]
        .map(String::from);
        assert_eq!(
            referenced_names(&entries).unwrap(),
            ["LOG_LEVEL", "HOST", "PORT", "token"]
        );
        let bindings = [
            ("APP_NAME", "ignored"),
            ("LOG_LEVEL", "debug"),
            ("HOST", "${PORT}"),
            ("PORT", "80"),
            ("TOKEN", "secret"),
        ];
        assert_eq!(
            render(&entries, bindings.into_iter()).unwrap(),
            [
                "APP_NAME=Citadel",
                "EMPTY=",
                "TEXT=one=two # three ",
                "LOG_LEVEL=debug",
                "URL=${PORT}:80",
                "ESC=${UNBOUND}",
                "token=secret"
            ]
        );
    }

    #[test]
    fn missing_or_mismatched_names_fail_without_disclosing_the_assignment() {
        for line in [
            "URL=private${host}",
            "URL=private${MISSING}",
            "URL=private${BROKEN",
        ] {
            let error = render(&[line.to_owned()], [("HOST", "secret")].into_iter()).unwrap_err();
            assert!(!error.contains("private"));
            assert!(!error.contains("secret"));
        }
    }

    #[test]
    fn imports_require_unique_mappings_and_hide_values() {
        let item = EnvironmentImport {
            name: "TOKEN".into(),
            value: "sentinel".into(),
            secret: true,
            inherited_revision: None,
        };
        assert!(!format!("{item:?}").contains("sentinel"));
        let items = std::slice::from_ref(&item);
        assert!(validate_import(items, &["TOKEN".into()]).is_ok());
        assert!(validate_import(items, &["TOKEN".into(), "token=old".into()]).is_err());
        assert!(validate_import(items, &["TOKEN=${OTHER}".into()]).is_err());
        assert!(validate_import(&[item.clone(), item], &["TOKEN".into()]).is_err());
    }
}

/// Operation-local evidence, separate from the durable redeployment baseline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BindingEvidence {
    pub keys: Vec<String>,
    pub revisions: Vec<String>,
}
