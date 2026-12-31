use super::*;
use citadel_stacks::files::FileComparison;

pub(super) fn duplicate_activity_info(
    input: &CreateStack,
    snapshot: StackActivitySnapshot,
) -> ActivityEventInfo {
    let Some(source) = input.duplicate_source.as_ref() else {
        return ActivityEventInfo::StackCreated { stack: snapshot };
    };
    let resource_id = source.id;
    let resource_name = source.name.clone();
    ActivityEventInfo::StackDuplicated {
        stack: snapshot,
        source: ActivitySourceResource {
            resource_type: ActivityResourceType::Stack,
            resource_id,
            resource_name,
        },
    }
}
pub(super) async fn insert_stack_activity(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    name: &str,
    platform: Uuid,
    actor: ActorId,
    info: ActivityEventInfo,
    status: ActivityStatus,
) -> Result<Uuid, StackError> {
    let event = ActivityEvent::new_stack_event(
        id,
        name.to_owned(),
        platform,
        actor,
        info,
        status,
        Utc::now(),
    )
    .map_err(|e| StackError::Storage(e.to_string()))?;
    insert_activity(tx, &event)
        .await
        .map_err(|e| StackError::Storage(e.to_string()))?;
    Ok(event.id())
}

fn unavailable() -> StackError {
    StackError::Storage("The protected Stack file comparison is unavailable.".into())
}

// Each activity owns an encrypted index into immutable input revisions. The
// Web Editor's inline Compose text is kept here, outside the activity feed.
// Updated events already store their changed file pairs in the same envelope.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum ActivityFiles {
    Changes(Vec<FileComparison>),
    Host {
        revision: String,
        previous: Option<String>,
    },
    Managed {
        current: ManagedInputs,
        previous: Option<ManagedInputs>,
    },
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ManagedInputs {
    pub compose: Option<String>,
    pub set: Option<Uuid>,
}

impl From<&StackSpec> for ManagedInputs {
    fn from(spec: &StackSpec) -> Self {
        Self {
            compose: spec.compose_file().map(str::to_owned),
            set: spec.common().file_set_id,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn insert_snapshot_activity(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    platform: Uuid,
    actor: ActorId,
    mut snapshot: StackActivitySnapshot,
    spec: &StackSpec,
    previous: Option<&StackSpec>,
    services: &[String],
    status: ActivityStatus,
    info: impl FnOnce(StackActivitySnapshot) -> ActivityEventInfo,
) -> Result<Uuid, StackError> {
    let id = snapshot.id;
    let name = snapshot.name.clone();
    let files = match spec {
        // Only successful full applies, creation and import persist the Host revision.
        StackSpec::Host {
            revision, snapshot, ..
        } if status == ActivityStatus::Failure || !services.is_empty() => snapshot
            .as_ref()
            .filter(|input| input.revision == *revision)
            .map(|input| {
                ActivityFiles::Changes(citadel_stacks::host::snapshot_files(None, input.clone()))
            }),
        StackSpec::Host { revision, .. } => Some(ActivityFiles::Host {
            revision: revision.clone(),
            previous: previous.and_then(|spec| match spec {
                StackSpec::Host { revision, .. } => Some(revision.clone()),
                _ => None,
            }),
        }),
        _ if key.is_some()
            && (spec.compose_file().is_some()
                || spec.common().file_set_id.is_some()
                || previous.is_some_and(|s| s.common().file_set_id.is_some())) =>
        {
            if let Some(set) = spec.common().file_set_id {
                // A never-deployed draft can be replaced immediately after creation.
                sqlx::query("UPDATE stackfilesets SET claimed=true WHERE stackid=$1 AND id=$2 AND NOT claimed")
                    .bind(id).bind(set).execute(&mut **tx).await.map_err(storage)?;
            }
            Some(ActivityFiles::Managed {
                current: spec.into(),
                previous: previous.map(Into::into),
            })
        }
        _ => None,
    };
    if let Some(release) = snapshot.stack_release.as_mut() {
        if !services.is_empty() {
            release["ServiceNames"] = json!(services);
        }
        if files.is_some() {
            release["FileSnapshot"] = json!(if previous.is_some() {
                "Compare"
            } else {
                "Snapshot"
            });
        }
        if let Some(old) = previous {
            release["PreviousSpec"] = activity_spec(old);
        }
    }
    let event =
        insert_stack_activity(tx, id, &name, platform, actor, info(snapshot), status).await?;
    if let Some(files) = files {
        save_activity_files(tx, key, actor, id, event, files).await?;
    }
    Ok(event)
}

async fn save_activity_files(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    actor: ActorId,
    id: Uuid,
    activity_id: Uuid,
    files: ActivityFiles,
) -> Result<(), StackError> {
    let bytes = zeroize::Zeroizing::new(
        serde_json::to_vec(&(id, activity_id, files)).map_err(|_| unavailable())?,
    );
    let encrypted = key
        .ok_or_else(unavailable)?
        .protect(&bytes)
        .map_err(|_| unavailable())?;
    sqlx::query(
        "INSERT INTO stackfilerevisions(stackid,id,kind,encryptedcontent,createdbyactorid)
            SELECT id,$2,'Environment',$3,$4 FROM stacks WHERE id=$1 FOR KEY SHARE",
    )
    .bind(id)
    .bind(activity_id)
    .bind(encrypted)
    .bind(actor.value())
    .execute(&mut **tx)
    .await
    .map_err(storage)?;
    Ok(())
}

pub(super) async fn activity_files(
    repo: &PostgresStackRepository,
    actor: ActorId,
    admin: bool,
    id: Uuid,
    query: citadel_stacks::files::ActivityFilesQuery,
) -> Result<Vec<FileComparison>, StackError> {
    let mut tx = repo.pool.begin().await.map_err(storage)?;
    ensure_access(&mut tx, actor, admin, id, policy::ReadStack::REQUIREMENT).await?;
    let host = query.stack_source == StackSource::Host;
    if host {
        ensure_access(&mut tx, actor, admin, id, policy::WriteStack::REQUIREMENT).await?;
    }
    // A caller cannot select a different source's permission rules.
    let (encrypted, applied): (String, bool) = sqlx::query_as(
        "SELECT r.encryptedcontent,a.eventtype='StackApplied' FROM stackfilerevisions r
         JOIN activityevents a ON a.id=r.id AND a.resourceid=r.stackid
         JOIN stacks s ON s.id=r.stackid AND s.stacksource=$4
         WHERE r.stackid=$1 AND r.id=$2 AND a.platformid=$3 AND a.eventtype IN
         ('StackUpdated','StackCreated','StackDuplicated','StackImported','StackApplied','StackRollback')
         AND a.resourcetype='Stack' AND r.kind='Environment'
         AND (s.stacksource<>'Host' OR EXISTS (SELECT 1 FROM stackhostsources WHERE stackid=s.id))",
    )
    .bind(id)
    .bind(query.activity_id)
    .bind(query.platform_id)
    .bind(query.stack_source.as_str())
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage)?
    .ok_or(StackError::NotFound)?;
    if host {
        authorize_private_files(&mut tx, actor, admin, id).await?;
    }
    let bytes = repo
        .protector
        .as_deref()
        .ok_or_else(unavailable)?
        .unprotect(&encrypted)
        .map_err(|_| unavailable())?;
    let (owner, event, record): (Uuid, Uuid, ActivityFiles) =
        serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
    if owner != id || event != query.activity_id {
        return Err(unavailable());
    }
    let files = match record {
        ActivityFiles::Host { revision, previous } if host => {
            let key = repo.protector.as_deref();
            let current = host::read(&mut tx, key, id, &revision).await?;
            let base = match previous {
                Some(old) => Some(host::read(&mut tx, key, id, &old).await?),
                None => None,
            };
            citadel_stacks::host::snapshot_files(base, current)
        }
        ActivityFiles::Managed { current, previous } if !host => {
            let has_set =
                current.set.is_some() || previous.as_ref().is_some_and(|p| p.set.is_some());
            let include_private =
                has_set && can_read_private_files(&mut tx, actor, admin, id).await?;
            repo.compare_inputs(
                &mut tx,
                id,
                previous,
                current,
                files::InputComparison::Snapshot { include_private },
            )
            .await?
        }
        ActivityFiles::Changes(mut files) => {
            if !host
                && files.iter().any(|file| file.role == "environment")
                && !can_read_private_files(&mut tx, actor, admin, id).await?
            {
                files.retain(|file| file.role != "environment");
            }
            files
        }
        _ => return Err(unavailable()),
    };
    // Apply opens in Snapshot mode. Start on a current file, even when
    // the only change was removing an attachment.
    let mut path = query.path;
    if applied && path.is_none() {
        path = files
            .iter()
            .find(|f| f.content.is_some())
            .map(|f| f.path.clone());
    }
    let changed = files.iter().any(|file| file.changed);
    let files = citadel_stacks::files::select_file(files, path.as_deref(), changed)?;
    files::audit_comparison(tx, actor, id, files).await
}

async fn can_read_private_files(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    admin: bool,
    id: Uuid,
) -> Result<bool, StackError> {
    match authorize_private_files(tx, actor, admin, id).await {
        Ok(()) => Ok(true),
        Err(StackError::Forbidden) => Ok(false),
        Err(error) => Err(error),
    }
}

async fn authorize_private_files(
    tx: &mut Transaction<'_, Postgres>,
    actor: ActorId,
    admin: bool,
    id: Uuid,
) -> Result<(), StackError> {
    ensure_access(tx, actor, admin, id, policy::ReadStackBindings::REQUIREMENT).await?;
    ensure_access(
        tx,
        actor,
        admin,
        id,
        policy::RevealPrivateEnvFiles::REQUIREMENT,
    )
    .await
}

// Keep the settings write uncommitted until the file outcome and the one
// Stack Updated event for this submission are also ready.
pub(super) struct PendingStackUpdate {
    pub tx: Transaction<'static, Postgres>,
    pub platform: Uuid,
    pub old_stack: StackActivitySnapshot,
    pub new_stack: StackActivitySnapshot,
    pub changes: Vec<FileComparison>,
}

impl PendingStackUpdate {
    pub(super) async fn commit(
        self,
        repo: &PostgresStackRepository,
        actor: ActorId,
        status: ActivityStatus,
    ) -> Result<(), StackError> {
        let Self {
            mut tx,
            platform,
            old_stack,
            new_stack,
            changes,
        } = self;
        let id = new_stack.id;
        let name = new_stack.name.clone();
        let activity_id = insert_stack_activity(
            &mut tx,
            id,
            &name,
            platform,
            actor,
            ActivityEventInfo::StackUpdated {
                old_stack,
                new_stack,
            },
            status,
        )
        .await?;
        if !changes.is_empty() {
            save_activity_files(
                &mut tx,
                repo.protector.as_deref(),
                actor,
                id,
                activity_id,
                ActivityFiles::Changes(changes),
            )
            .await?;
        }
        tx.commit().await.map_err(storage)
    }
}
