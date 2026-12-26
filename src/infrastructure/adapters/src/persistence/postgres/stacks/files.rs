use super::*;
use citadel_primitives::file_binding::{FileBinding, INVALID};
use citadel_stacks::files::{FileKind, FileRequest, StackFile};

fn unavailable() -> StackError {
    StackError::Storage("A Stack file revision could not be opened.".into())
}
async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    id: Uuid,
    set: Option<Uuid>,
    action: &str,
    paths: &[String],
) -> Result<(), StackError> {
    sqlx::query(
        "INSERT INTO stackfileaudit(id,stackid,filesetid,actorid,action,paths) VALUES($1,$2,$3,$4,$5,$6)",
    )
    .bind(Uuid::now_v7())
    .bind(id)
    .bind(set)
    .bind(actor.value())
    .bind(action)
    .bind(paths)
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
    Ok(())
}
async fn descriptors(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    set: Option<Uuid>,
) -> Result<Vec<StackFile>, StackError> {
    let Some(set) = set else { return Ok(vec![]) };
    let files: Value =
        sqlx::query_scalar("SELECT files FROM stackfilesets WHERE stackid=$1 AND id=$2")
            .bind(id)
            .bind(set)
            .fetch_one(&mut **tx)
            .await
            .map_err(storage)?;
    serde_json::from_value(files).map_err(|_| unavailable())
}

impl PostgresStackRepository {
    async fn open_revision(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
        file: &StackFile,
    ) -> Result<(String, Vec<FileBinding>), StackError> {
        let kind = match file.kind {
            FileKind::Environment => "Environment",
            FileKind::Config => "Config",
        };
        let (encrypted,links): (String,Option<String>) = sqlx::query_as(
            "SELECT encryptedcontent,encryptedbindings FROM stackfilerevisions WHERE stackid=$1 AND id=$2 AND kind=$3",
        )
        .bind(id)
        .bind(file.revision)
        .bind(kind)
        .fetch_one(&mut **tx)
        .await
        .map_err(storage)?;
        let bytes = self
            .protector
            .as_ref()
            .ok_or_else(unavailable)?
            .unprotect(&encrypted)
            .map_err(|_| unavailable())?;
        let bindings = if let Some(links) = links {
            let clear = self
                .protector
                .as_ref()
                .ok_or_else(unavailable)?
                .unprotect(&links)
                .map_err(|_| unavailable())?;
            serde_json::from_slice(&clear).map_err(|_| unavailable())?
        } else {
            Vec::new()
        };
        Ok((
            std::str::from_utf8(&bytes)
                .map_err(|_| unavailable())?
                .to_owned(),
            bindings,
        ))
    }

    pub(super) async fn hydrate_files(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
        spec: &mut StackSpec,
    ) -> Result<(), StackError> {
        let mut files = descriptors(tx, id, spec.common().file_set_id).await?;
        if files.is_empty() {
            return Ok(());
        }
        for file in &mut files {
            let (text, links) = self.open_revision(tx, id, file).await?;
            file.content = Some(text);
            file.bindings = (!links.is_empty()).then_some(links);
        }
        spec.common_mut().files = Some(files);
        Ok(())
    }

    pub(super) async fn save_files(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        actor: ActorId,
        admin: bool,
        id: Uuid,
        old: Option<Uuid>,
        spec: &mut StackSpec,
    ) -> Result<(), StackError> {
        if spec.common().file_set_id != old {
            return Err(StackError::Conflict(
                "The Stack file set changed. Reload before saving.".into(),
            ));
        }
        let previous = descriptors(tx, id, old).await?;
        let Some(mut files) = spec.common_mut().files.take() else {
            return citadel_stacks::files::validate(&previous, spec);
        };
        let private = |f: &StackFile| f.kind == FileKind::Environment;
        // The metadata endpoint omits private entries without binding read.
        // Saving an ordinary config must preserve those invisible entries.
        if previous.iter().any(private) && !files.iter().any(private) {
            match ensure_access(tx, actor, admin, id, policy::ReadStackBindings::REQUIREMENT).await
            {
                Err(StackError::Forbidden) => {
                    files.extend(previous.iter().filter(|f| private(f)).cloned())
                }
                other => other?,
            }
        }
        citadel_stacks::files::validate(&files, spec)?;
        if previous
            .iter()
            .filter(|f| private(f))
            .ne(files.iter().filter(|f| private(f)))
        {
            ensure_access(
                tx,
                actor,
                admin,
                id,
                policy::WriteStackBindings::REQUIREMENT,
            )
            .await?;
        }
        // A writer may replace a private file from scratch. Editing a stored
        // revision also requires reveal access, including for no-op comparisons.
        if files.iter().any(|f| {
            private(f) && (f.content.is_some() || f.bindings.is_some()) && f.revision.is_some()
        }) {
            ensure_access(tx, actor, admin, id, policy::ReadStackBindings::REQUIREMENT).await?;
            ensure_access(
                tx,
                actor,
                admin,
                id,
                policy::RevealPrivateEnvFiles::REQUIREMENT,
            )
            .await?;
        }
        let mut seen = std::collections::BTreeSet::new();
        for file in &mut files {
            if let Some(rev) = file.revision
                && (!seen.insert(rev)
                    || !previous
                        .iter()
                        .any(|f| f.kind == file.kind && f.revision == Some(rev)))
            {
                return Err(StackError::Validation(
                    "Use a current revision belonging to this Stack and file type.".into(),
                ));
            }
        }
        // Check the complete bundle, including previously saved bytes and files
        // newly selected for interpolation. Never persist plaintext in the manifest.
        for file in &mut files {
            if file.revision.is_some() {
                let (saved, links) = self.open_revision(tx, id, file).await?;
                let changed = file.content.as_ref().is_some_and(|text| *text != saved);
                if changed && !links.is_empty() && file.bindings.is_none() {
                    return Err(StackError::Validation(INVALID.into()));
                }
                if changed || file.bindings.as_ref().is_some_and(|b| *b != links) {
                    file.revision = None;
                }
                file.content.get_or_insert(saved);
                file.bindings.get_or_insert(links);
            }
        }
        citadel_stacks::files::validate(&files, spec)?;
        let links = files
            .iter()
            .filter(|f| f.revision.is_none())
            .flat_map(|f| f.bindings.iter().flatten().cloned())
            .collect::<Vec<_>>();
        super::super::bindings::files::validate(tx, "Stack", id, &links)
            .await
            .map_err(StackError::Validation)?;
        for file in &mut files {
            let text = file.content.take().ok_or_else(unavailable)?;
            let links = file.bindings.take().unwrap_or_default();
            if file.revision.is_some() {
                continue;
            }
            let encrypted = self
                .protector
                .as_ref()
                .ok_or_else(unavailable)?
                .protect(text.as_bytes())
                .map_err(|_| unavailable())?;
            let encrypted_links = if links.is_empty() {
                None
            } else {
                let bytes = serde_json::to_vec(&links).map_err(|_| unavailable())?;
                Some(
                    self.protector
                        .as_ref()
                        .ok_or_else(unavailable)?
                        .protect(&bytes)
                        .map_err(|_| unavailable())?,
                )
            };
            let rev = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO stackfilerevisions(stackid,id,kind,encryptedcontent,createdbyactorid,encryptedbindings)
                 VALUES($1,$2,$3,$4,$5,$6)",
            )
            .bind(id)
            .bind(rev)
            .bind(if private(file) {
                "Environment"
            } else {
                "Config"
            })
            .bind(encrypted)
            .bind(actor.value())
            .bind(encrypted_links)
            .execute(&mut **tx)
            .await
            .map_err(storage)?;
            file.revision = Some(rev);
        }
        citadel_stacks::files::validate_removed_configs(&previous, &files, spec)?;
        if files == previous {
            return Ok(());
        }
        let set = if files.is_empty() {
            None
        } else {
            let set = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO stackfilesets(stackid,id,files,createdbyactorid) VALUES($1,$2,$3,$4)",
            )
            .bind(id)
            .bind(set)
            .bind(serde_json::to_value(&files).map_err(storage)?)
            .bind(actor.value())
            .execute(&mut **tx)
            .await
            .map_err(storage)?;
            Some(set)
        };
        spec.common_mut().file_set_id = set;
        let paths = previous
            .iter()
            .enumerate()
            .filter(|(index, file)| files.get(*index) != Some(*file))
            .chain(
                files
                    .iter()
                    .enumerate()
                    .filter(|(index, file)| previous.get(*index) != Some(*file)),
            )
            .map(|(_, file)| file.path.clone())
            .collect::<std::collections::BTreeSet<_>>();
        audit(
            tx,
            actor,
            id,
            set,
            "Save",
            &paths.into_iter().collect::<Vec<_>>(),
        )
        .await
    }

    pub(super) async fn read_files(
        &self,
        actor: ActorId,
        admin: bool,
        id: Uuid,
        request: FileRequest,
    ) -> Result<Vec<StackFile>, StackError> {
        let mut tx = self.pool.begin().await.map_err(storage)?;
        ensure_access(&mut tx, actor, admin, id, policy::ReadStack::REQUIREMENT).await?;
        let value: Value = sqlx::query_scalar(
            "SELECT r.spec FROM stacks s
             JOIN stackreleases r ON r.stackid=s.id AND r.id=s.currentstackreleaseid
             WHERE s.id=$1 AND s.stacksource<>'Host' FOR SHARE OF s,r",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage)?
        .ok_or(StackError::NotFound)?;
        let set = StackSpec::from_storage_value(value)?.common().file_set_id;
        let mut files = descriptors(&mut tx, id, set).await?;
        if files.iter().any(|f| f.kind == FileKind::Environment) {
            match ensure_access(
                &mut tx,
                actor,
                admin,
                id,
                policy::ReadStackBindings::REQUIREMENT,
            )
            .await
            {
                Err(StackError::Forbidden) => files.retain(|f| f.kind == FileKind::Config),
                other => other?,
            }
        }
        if let FileRequest::Reveal(rev) | FileRequest::Download(rev) = request {
            files.retain(|f| f.revision == Some(rev));
            let file = files.first_mut().ok_or(StackError::NotFound)?;
            if file.kind == FileKind::Environment {
                ensure_access(
                    &mut tx,
                    actor,
                    admin,
                    id,
                    policy::RevealPrivateEnvFiles::REQUIREMENT,
                )
                .await?;
                let action = if matches!(request, FileRequest::Download(_)) {
                    "Download"
                } else {
                    "Reveal"
                };
                audit(
                    &mut tx,
                    actor,
                    id,
                    set,
                    action,
                    std::slice::from_ref(&file.path),
                )
                .await?;
            }
            let (text, links) = self.open_revision(&mut tx, id, file).await?;
            file.content = Some(text);
            file.bindings = (!links.is_empty()).then_some(links);
        }
        tx.commit().await.map_err(storage)?;
        Ok(files)
    }
}

// The Stack and current release are locked by the edit. Only remove the
// displaced draft, and only its revisions absent from every remaining set.
pub(super) async fn discard_draft(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    old: Uuid,
) -> Result<(), StackError> {
    let removed: Option<sqlx::types::Json<Vec<StackFile>>> = sqlx::query_scalar(
        "DELETE FROM stackfilesets WHERE stackid=$1 AND id=$2 AND NOT claimed
         AND NOT EXISTS (SELECT 1 FROM stackreleases WHERE stackid=$1 AND spec->>'FileSetId'=$2::uuid::text)
         AND NOT EXISTS (SELECT 1 FROM stacks WHERE id=$1 AND lastappliedfilesetid=$2)
         RETURNING files")
        .bind(id).bind(old).fetch_optional(&mut **tx).await.map_err(storage)?;
    if let Some(files) = removed {
        let revisions = files
            .iter()
            .filter_map(|file| file.revision)
            .collect::<Vec<_>>();
        sqlx::query(
            "DELETE FROM stackfilerevisions r WHERE stackid=$1 AND id=ANY($2)
          AND NOT EXISTS (SELECT 1 FROM stackfilesets s, jsonb_array_elements(s.files) f
                          WHERE s.stackid=$1 AND f->>'revision'=r.id::text)",
        )
        .bind(id)
        .bind(revisions)
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    }
    Ok(())
}
