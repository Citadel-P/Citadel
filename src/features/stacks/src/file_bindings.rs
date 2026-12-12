use crate::{StackError, environment, validation};
use citadel_primitives::file_binding::{self, FileBinding, Values, append, tokens};
use std::collections::BTreeSet;

pub(crate) fn validate_env(
    text: &str,
    links: &[FileBinding],
    project: bool,
) -> Result<(), StackError> {
    let mut local = BTreeSet::new();
    let mut eligible = std::collections::BTreeMap::<_, BTreeSet<_>>::new();
    environment::assignments(text, &mut (12 * 1024 * 1024), false, |key, span, quote| {
        if quote != Some('\'') {
            for token in tokens(&text[span]) {
                if !token.escaped && !local.contains(token.name) {
                    eligible.entry(token.name).or_default().insert(key);
                }
            }
        }
        local.insert(key);
        Ok(())
    })?;
    file_binding::validate(links, eligible.keys().copied(), !project)
        .map_err(StackError::Validation)?;
    for link in links.iter().filter(|l| l.kind == "Secret") {
        if eligible[link.name.as_str()] != link.destinations.iter().map(String::as_str).collect() {
            return Err(validation(file_binding::INVALID));
        }
    }
    Ok(())
}

fn unsupported() -> StackError {
    validation(
        "A linked environment value cannot be represented safely. Use a single-line assignment supported by this platform.",
    )
}

fn encode(out: &mut String, text: &str, linked: bool) -> Result<(), StackError> {
    for ch in text.chars() {
        if matches!(ch, '\\' | '"') || (linked && ch == '$') {
            out.push(if ch == '$' { '$' } else { '\\' });
        }
        out.push(ch);
        if out.len() > file_binding::LIMIT {
            return Err(validation(file_binding::TOO_LARGE));
        }
    }
    Ok(())
}

// Keep Compose from parsing $HOST followed by a linked value as a longer
// variable name. Only inspect the template, never the substituted data.
fn compose_prefix(out: &mut String, prefix: &str, quoted: bool) -> Result<(), StackError> {
    let variable = prefix.rsplit_once('$').filter(|(before, name)| {
        // $$ escapes a dollar. Inside double quotes, \$ does too.
        let head = before.trim_end_matches('$');
        let dollars = before.len() - head.len();
        let slashes = if quoted {
            head.len() - head.trim_end_matches('\\').len()
        } else {
            0
        };
        environment::valid_key(name) && (dollars + slashes).is_multiple_of(2)
    });
    let text = variable.map_or(prefix, |(before, _)| before);
    if quoted {
        append(out, text).map_err(StackError::Validation)?;
    } else {
        encode(out, text, false)?;
    }
    if let Some((_, name)) = variable {
        append(out, &format!("${{{name}}}")).map_err(StackError::Validation)?;
    }
    Ok(())
}

pub(crate) fn render_env(
    text: &str,
    links: &[FileBinding],
    values: &Values<'_>,
    swarm: bool,
    project: bool,
    service: bool,
) -> Result<String, StackError> {
    let mut out = String::new();
    let names = links
        .iter()
        .map(|l| l.name.as_str())
        .collect::<BTreeSet<_>>();
    let mut local = BTreeSet::new();
    let mut cursor = 0;
    environment::assignments(text, &mut (12 * 1024 * 1024), false, |key, span, quote| {
        let raw = &text[span.clone()];
        let body = if quote.is_some() {
            &raw[1..raw.len() - 1]
        } else {
            raw
        };
        let multiline = body.contains(['\n', '\r']);
        let mut content = String::new();
        let mut pos = 0;
        if quote != Some('\'') {
            for token in tokens(body) {
                if !token.escaped && (local.contains(token.name) || !names.contains(token.name)) {
                    continue;
                }
                // Compose already decodes $$ in unquoted and double-quoted assignments.
                if token.escaped && !swarm {
                    continue;
                }
                let prefix = &body[pos..token.start];
                if prefix.ends_with('\\') || (swarm && multiline) {
                    return Err(unsupported());
                }
                let value = if token.escaped {
                    &body[token.start + 1..token.end]
                } else {
                    *values
                        .get(&token.name.to_ascii_lowercase())
                        .ok_or_else(unsupported)?
                };
                if value.contains(['\n', '\r', '\0']) {
                    return Err(unsupported());
                }
                if swarm
                    && project
                    && (prefix.contains('$') || (quote.is_some() && prefix.contains('\\')))
                {
                    return Err(unsupported());
                }
                if swarm {
                    append(&mut content, prefix).map_err(StackError::Validation)?;
                    append(&mut content, value).map_err(StackError::Validation)?;
                } else {
                    compose_prefix(&mut content, prefix, quote.is_some())?;
                    encode(&mut content, value, true)?;
                }
                pos = token.end;
            }
        }
        local.insert(key);
        if pos == 0 {
            return Ok(());
        }
        append(&mut out, &text[cursor..span.start]).map_err(StackError::Validation)?;
        if swarm || quote.is_some() {
            append(&mut content, &body[pos..]).map_err(StackError::Validation)?
        } else {
            encode(&mut content, &body[pos..], false)?
        }
        if swarm {
            // Native stack deploy reads service env_file as raw key=value lines.
            // Project values instead pass through Core's project parser.
            if service
                && (text[span.end..]
                    .split(['\n', '\r'])
                    .next()
                    .is_some_and(|s| !s.is_empty())
                    || !text[..span.start]
                        .rsplit('\n')
                        .next()
                        .is_some_and(|s| s.strip_suffix('=') == Some(key))
                    || content.len() + key.len() >= 65535)
            {
                return Err(unsupported());
            }
            if project
                && (content.trim() != content
                    || content.contains(" #")
                    || content.contains('$')
                    || content.starts_with(['\'', '"']))
            {
                if service
                    || content.contains('\'')
                    || content.ends_with('\\')
                    || body[pos..].contains('$')
                {
                    return Err(unsupported());
                }
                out.push('\'');
                append(&mut out, &content).map_err(StackError::Validation)?;
                out.push('\'');
            } else {
                append(&mut out, &content).map_err(StackError::Validation)?;
            }
        } else {
            out.push('"');
            append(&mut out, &content).map_err(StackError::Validation)?;
            out.push('"');
        }
        cursor = span.end;
        Ok(())
    })?;
    append(&mut out, &text[cursor..]).map_err(StackError::Validation)?;
    if swarm && project {
        environment::parse_project(&out, &mut (12 * 1024 * 1024), true)?;
    }
    Ok(out)
}

/// Stage from the claimed templates, leaving both the claim and the saved
/// source untouched. Re-run mount preparation using the rendered identities.
pub(crate) fn render(
    source: &mut crate::StackApplySource,
    claim: &crate::StackOperationClaim,
    consumed: &BTreeSet<String>,
    resolved: &crate::ResolvedStackBindings,
) -> Result<(), StackError> {
    let mut copy = claim.clone();
    let swarm = claim.platform_type == citadel_platforms::PlatformKind::DockerSwarm;
    let values = resolved
        .entries
        .iter()
        .map(|entry| (entry.name.to_ascii_lowercase(), entry.value.as_str()))
        .collect();
    for file in copy.spec.common_mut().files.iter_mut().flatten() {
        let Some(links) = file.bindings.take().filter(|l| !l.is_empty()) else {
            continue;
        };
        let service = consumed.contains(&file.path);
        if !service && !file.project {
            continue;
        }
        let text = file.content.as_deref().ok_or_else(unsupported)?;
        file.content = Some(match file.kind {
            crate::files::FileKind::Environment => {
                render_env(text, &links, &values, swarm, file.project, service)?
            }
            crate::files::FileKind::Config => {
                let rendered = file_binding::render_config(text, &links, &values)
                    .map_err(StackError::Validation)?;
                file.revision = Some(file_binding::material_id(
                    claim.stack_id,
                    &file.path,
                    &rendered,
                ));
                rendered
            }
        });
    }
    crate::files::prepare(source, &copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;
    fn secret() -> FileBinding {
        FileBinding {
            name: "TOKEN".into(),
            binding_id: Uuid::now_v7(),
            scope: "Stack".into(),
            kind: "Secret".into(),
            secret_ref: Some(Uuid::now_v7()),
            destinations: vec!["PASSWORD".into()],
        }
    }
    #[test]
    fn secret_needs_explicit_destinations_and_service_only_delivery() {
        let text = "# ${TOKEN}\nPASSWORD=${TOKEN}\nIGNORE='${TOKEN}'\nK=${X:-${TOKEN}}\nL=$${TOKEN}\nA=one # ${TOKEN}";
        validate_env(text, &[secret()], false).unwrap();
        assert!(validate_env(text, &[secret()], true).is_err());
        assert!(validate_env(&format!("{text}\nOTHER=${{TOKEN}}"), &[secret()], false).is_err());
        assert!(validate_env("TOKEN=local\nPASSWORD=${TOKEN}", &[secret()], false).is_err());
        assert!(validate_env("PASSWORD=$${TOKEN}", &[secret()], false).is_err());
        assert!(validate_env("PASSWORD= # ${TOKEN}", &[secret()], false).is_err());
    }
    #[test]
    fn mixed_native_and_linked_values_preserve_local_precedence_and_line_endings() {
        let text = "HOST=api\r\nPASSWORD=\"https://${HOST}:${TOKEN}\" # hi\r\nTOKEN=local\r\nSECOND=${TOKEN}\r\n";
        let values = Values::from([("token".into(), "a #=${OTHER}")]);
        assert_eq!(
            render_env(text, &[secret()], &values, false, false, true).unwrap(),
            "HOST=api\r\nPASSWORD=\"https://${HOST}:a #=$${OTHER}\" # hi\r\nTOKEN=local\r\nSECOND=${TOKEN}\r\n"
        );
    }
    #[test]
    fn compose_keeps_native_names_separate_from_linked_text() {
        let render = |text, value| {
            render_env(
                text,
                &[secret()],
                &Values::from([("token".into(), value)]),
                false,
                false,
                true,
            )
            .unwrap()
        };
        assert_eq!(
            render("HOST=local\nPASSWORD=$HOST${TOKEN}", "xyz"),
            "HOST=local\nPASSWORD=\"${HOST}xyz\""
        );
        assert_eq!(
            render("PASSWORD=\"$HOST${TOKEN}suffix\"", ""),
            "PASSWORD=\"${HOST}suffix\""
        );
        assert_eq!(
            render("PASSWORD=$$HOST${TOKEN}", "xyz"),
            "PASSWORD=\"$$HOSTxyz\""
        );
        assert_eq!(
            render("PASSWORD=$$$HOST${TOKEN}", "$HOST"),
            "PASSWORD=\"$$${HOST}$$HOST\""
        );
        assert_eq!(
            render(r#"PASSWORD="\$HOST${TOKEN}""#, "xyz"),
            r#"PASSWORD="\$HOSTxyz""#
        );
        assert_eq!(
            render(r#"PASSWORD="\$$HOST${TOKEN}""#, "xyz"),
            r#"PASSWORD="\$${HOST}xyz""#
        );
    }

    #[test]
    fn standalone_multiline_template_preserves_native_text_and_empty_values() {
        let text = "PASSWORD=\"line 1\r\n${TOKEN} ${X:-${TOKEN}}\" # comment\r\n";
        let values = Values::from([("token".into(), "")]);
        validate_env(text, &[secret()], false).unwrap();
        assert_eq!(
            render_env(text, &[secret()], &values, false, false, true).unwrap(),
            "PASSWORD=\"line 1\r\n ${X:-${TOKEN}}\" # comment\r\n"
        );
        assert!(render_env(text, &[secret()], &values, true, false, true).is_err());
    }
    #[test]
    fn literal_values_cannot_inject_assignments() {
        for swarm in [true, false] {
            let render = |value: &str| {
                render_env(
                    "PASSWORD=${TOKEN}\n",
                    &[secret()],
                    &Values::from([("token".into(), value)]),
                    swarm,
                    false,
                    true,
                )
            };
            assert!(render("a\nB=2").is_err());
            assert!(render("a\rB=2").is_err());
            assert!(render(&"a".repeat(512001)).is_err());
            let rendered = render("a # \"x\" \\ ${OTHER}").unwrap();
            assert_eq!(
                rendered,
                if swarm {
                    "PASSWORD=a # \"x\" \\ ${OTHER}\n"
                } else {
                    "PASSWORD=\"a # \\\"x\\\" \\\\ $${OTHER}\"\n"
                }
            );
        }
    }
}
