//! Use the same winning rows for link validation and resolution. A checked link
//! cannot be redirected by a second lookup by name during provider I/O.
use citadel_primitives::file_binding::FileBinding;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Row, postgres::PgRow};
use uuid::Uuid;

pub(crate) const REVIEW: &str = "A file binding is missing or has changed. Open Variable references in the affected file and confirm the new source or unlink it.";

pub(crate) fn source(row: &PgRow) -> Result<Option<FileBinding>, sqlx::Error> {
    // Check eligibility after choosing the winner. A revoked workload secret
    // still shadows the global binding, but cannot be offered as a file link.
    if !row.try_get::<bool, _>("allowed")? {
        return Ok(None);
    }
    let binding_id: Uuid = row.try_get("id")?;
    let kind: String = row.try_get("kind")?;
    let secret_ref = match kind.as_str() {
        "Variable" => None,
        "Secret"
            if row.try_get::<Option<&str>, _>("secretdeliverymode")?
                == Some("EnvironmentVariable") =>
        {
            let Some(secret) = row.try_get::<Option<Uuid>, _>("secretid")? else {
                return Ok(None);
            };
            // Bind the reference to this alias and Secret, without publishing
            // the Secret ID through resource lookup or hashing any secret bytes.
            let digest = Sha256::new()
                .chain_update(binding_id.as_bytes())
                .chain_update(secret.as_bytes())
                .finalize();
            Some(Uuid::from_slice(&digest[..16]).expect("digest prefix"))
        }
        _ => return Ok(None),
    };
    Ok(Some(FileBinding {
        destinations: vec![],
        name: row.try_get("name")?,
        binding_id,
        scope: row.try_get("scope")?,
        kind,
        secret_ref,
    }))
}

/// Discovery requests the full catalog without values. Save and Apply only
/// need the names referenced by the workload.
pub(crate) async fn winning_rows<'e>(
    db: impl sqlx::Executor<'e, Database = sqlx::Postgres>,
    scope: &str,
    id: Option<Uuid>,
    keys: Option<&[String]>,
    read_values: bool,
) -> Result<Vec<PgRow>, sqlx::Error> {
    sqlx::query(
        r#"SELECT id,name,kind,scope,CASE WHEN $4 THEN value END AS value,
                  secretid,secretdeliverymode,targetpath,allowed,revision,
                  encode(sha256(convert_to(concat_ws('/',revision,allowed,
                    (SELECT concat_ws('/',d.xmin,c.materialrevision,i.xmin)
                     FROM secretdefinitions d LEFT JOIN credentials c ON c.id=d.credentialid
                     LEFT JOIN internalsecretvalues i ON i.secretid=d.id WHERE d.id=w.secretid),
                    (SELECT string_agg(g.xmin::text,',' ORDER BY g.scope) FROM secretusegrants g WHERE g.secretid=w.secretid
                     AND ((g.scope='Global' AND g.resourceid='00000000-0000-0000-0000-000000000000') OR (g.scope=$1 AND g.resourceid=$2)))
                  ),'UTF8')),'hex') AS execution_revision
           FROM workload_binding_sources($1,$2,$3) w ORDER BY lower(name)"#,
    )
    .bind(scope)
    .bind(id)
    .bind(keys)
    .bind(read_values)
    .fetch_all(db)
    .await
}

pub(crate) async fn effective<'e>(
    db: impl sqlx::Executor<'e, Database = sqlx::Postgres>,
    scope: &str,
    id: Uuid,
    names: &[String],
    links: &[FileBinding],
    read_values: bool,
) -> Result<Option<Vec<PgRow>>, sqlx::Error> {
    let keys = names
        .iter()
        .chain(links.iter().map(|l| &l.name))
        .map(|n| n.to_ascii_lowercase())
        .collect::<Vec<_>>();
    if keys.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let rows = winning_rows(db, scope, Some(id), Some(&keys), read_values).await?;
    if !links.is_empty() {
        let mut sources = std::collections::BTreeMap::new();
        let selected = links
            .iter()
            .map(|l| l.name.to_ascii_lowercase())
            .collect::<std::collections::BTreeSet<_>>();
        for row in &rows {
            if !selected.contains(&row.try_get::<&str, _>("name")?.to_ascii_lowercase()) {
                continue;
            }
            let Some(s) = source(row)? else {
                return Ok(None);
            };
            sources.insert(s.name.to_ascii_lowercase(), s);
        }
        for link in links {
            let Some(s) = sources.get(&link.name.to_ascii_lowercase()) else {
                return Ok(None);
            };
            if s.binding_id != link.binding_id
                || s.scope != link.scope
                || s.kind != link.kind
                || s.secret_ref != link.secret_ref
            {
                return Ok(None);
            }
        }
    }
    Ok(Some(rows))
}

/// Durable binding status is derived from the exact winning rows used
/// during verification. Never store resolved values or execution tokens.
pub(crate) fn source_baseline(
    names: &[String],
    links: &[FileBinding],
    rows: &[PgRow],
) -> Result<serde_json::Value, sqlx::Error> {
    // Keep absent Compose references so adding a binding can replace a default.
    let mut sources = names
        .iter()
        .map(|name| (name.to_ascii_lowercase(), serde_json::json!({})))
        .collect::<serde_json::Map<_, _>>();
    for row in rows {
        let name = row.try_get::<&str, _>("name")?.to_ascii_lowercase();
        let revision: serde_json::Value = row.try_get("revision")?;
        let linked = links
            .iter()
            .any(|link| link.name.eq_ignore_ascii_case(&name));
        sources.insert(
            name,
            serde_json::json!({"source": revision, "linked": linked}),
        );
    }
    Ok(serde_json::Value::Object(sources))
}

pub(crate) async fn stage_sources(
    pool: &sqlx::PgPool,
    scope: &str,
    id: Uuid,
    version: i64,
    names: &[String],
    links: &[FileBinding],
    rows: &[PgRow],
) -> Result<(), sqlx::Error> {
    if names.is_empty() && links.is_empty() {
        return Ok(());
    }
    let sources = source_baseline(names, links, rows)?;
    let sql = match scope {
        "Deployment" => {
            "UPDATE deployments SET applyingbindings=$3 WHERE id=$1 AND rowversion=$2 AND controlstate='Processing'"
        }
        "Stack" => {
            "UPDATE stacks SET applyingbindings=$3 WHERE id=$1 AND rowversion=$2 AND controlstate='Processing'"
        }
        "SwarmService" => {
            "UPDATE swarmservices SET applyingbindings=$3 WHERE id=$1 AND rowversion=$2 AND controlstate='Processing'"
        }
        _ => {
            return Err(sqlx::Error::Protocol(
                "Unknown workload binding scope".into(),
            ));
        }
    };
    let result = sqlx::query(sql)
        .bind(id)
        .bind(version)
        .bind(sources)
        .execute(pool)
        .await?;
    if result.rows_affected() != 1 {
        return Err(sqlx::Error::RowNotFound);
    }
    Ok(())
}

pub(crate) async fn validate(
    db: &mut PgConnection,
    scope: &str,
    id: Uuid,
    links: &[FileBinding],
) -> Result<(), String> {
    effective(db, scope, id, &[], links, false)
        .await
        .map_err(|_| "Could not check file bindings.")?
        .ok_or(REVIEW)?;
    Ok(())
}

pub(crate) fn evidence(
    names: &[String],
    links: &[FileBinding],
    rows: &[PgRow],
) -> citadel_primitives::environment::BindingEvidence {
    citadel_primitives::environment::BindingEvidence {
        keys: names
            .iter()
            .chain(links.iter().map(|l| &l.name))
            .map(|key| key.to_ascii_lowercase())
            .collect(),
        revisions: rows
            .iter()
            .map(|row| row.get("execution_revision"))
            .collect(),
    }
}

pub(crate) async fn still_current(
    pool: &sqlx::PgPool,
    scope: &str,
    target: Uuid,
    expected: &citadel_primitives::environment::BindingEvidence,
) -> Result<bool, sqlx::Error> {
    if expected.keys.is_empty() {
        return Ok(expected.revisions.is_empty());
    }
    let current = winning_rows(pool, scope, Some(target), Some(&expected.keys), false).await?;
    Ok(current.iter().all(|row| row.get::<bool, _>("allowed"))
        && current
            .iter()
            .map(|row| row.get::<&str, _>("execution_revision"))
            .eq(expected.revisions.iter().map(String::as_str)))
}
