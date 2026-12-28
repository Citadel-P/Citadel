use super::*;

/// Scan numbers order competing results. Review proofs contain semantic
/// versions and normalized observations, never a polling timestamp.
pub(super) async fn lock(
    tx: &mut Transaction<'_, Postgres>,
    target: &Target,
    stack: Uuid,
    selection: &HostSpec,
) -> Result<Value, StackError> {
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,213))")
        .bind(format!("{}/{}", target.daemon, selection.project_name()))
        .execute(&mut **tx)
        .await
        .map_err(storage)?;
    sqlx::query_scalar("SELECT jsonb_build_array(s.rowversion,l.selectionrevision,l.policyrevision,l.grantrevision,l.deploymentrevision,
         l.membershiprevision,l.evidencerevision,l.confirmedreleaseid) FROM hoststacklinks l JOIN stacks s ON s.id=l.stackid
         WHERE l.stackid=$1 AND l.generation=$2 AND l.daemonid=$3 AND l.platformid=$4 AND l.project=$5 AND l.desiredselection=$6
           AND l.treeidentity=$7 AND l.mappingrevision=$8 AND s.stacksource='Host' AND s.controlstate='Idle' AND NOT l.requiresreview
           AND NOT EXISTS(SELECT FROM hoststackattempts a WHERE a.generation=l.generation AND a.settledat IS NULL)
         FOR UPDATE OF l,s")
        .bind(stack).bind(link.generation).bind(&target.daemon).bind(target.platform).bind(selection.project_name())
        .bind(StackSpec::Host(selection.clone()).to_storage_value()?).bind(&link.tree).bind(&link.mapping)
        .fetch_optional(&mut **tx).await.map_err(storage)?.ok_or(StackError::ProjectIdentityChanged)
}

pub(super) struct Review<'a> {
    pub key: Protector<'a>,
    pub caller: SourceCaller,
    pub target: &'a Target,
    pub stack: Uuid,
    pub revisions: Value,
    pub purpose: &'static str,
}
impl Review<'_> {
    pub async fn check(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        review: Option<Uuid>,
        payload: impl serde::Serialize,
    ) -> Result<Option<Uuid>, StackError> {
        let id = review.unwrap_or_else(Uuid::now_v7);
        let link = self
            .target
            .link
            .as_ref()
            .ok_or(StackError::ProjectIdentityChanged)?;
        let bytes = Zeroizing::new(
            serde_json::to_vec(&(
                "HostReviewV1",
                self.purpose,
                id,
                self.stack,
                link.generation,
                self.target.platform,
                &self.target.daemon,
                self.target.policy_revision,
                self.caller.actor.value(),
                self.caller.credential,
                &self.revisions,
                payload,
            ))
            .map_err(storage)?,
        );
        let evidence =
            serde_json::to_string(&<[u8; 32]>::from(Sha256::digest(&*bytes))).map_err(storage)?;
        if review.is_none() {
            self.issue(tx, id, &evidence).await?;
            return Ok(Some(id));
        }
        self.consume(tx, id, &evidence).await?;
        Ok(None)
    }

    /// Linked reviews share a lifetime and caller fence. Each operation
    /// keeps its own evidence format. Open guards survive save previews.
    pub(super) async fn issue(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
        evidence: &str,
    ) -> Result<(), StackError> {
        let link = self
            .target
            .link
            .as_ref()
            .ok_or(StackError::ProjectIdentityChanged)?;
        sqlx::query("DELETE FROM hoststackreviews WHERE expiresat<=clock_timestamp()")
            .execute(&mut **tx)
            .await
            .map_err(storage)?;
        sqlx::query("INSERT INTO hoststackreviews(id,actorid,credentialid,platformid,generation,purpose,expiresat,sealedevidence)
             VALUES($1,$2,$3,$4,$5,$6,now()+interval '5 minutes', $7)")
            .bind(id).bind(self.caller.actor.value()).bind(self.caller.credential).bind(self.target.platform).bind(link.generation)
            .bind(self.purpose).bind(seal(self.key,evidence).map_err(storage)?).execute(&mut **tx).await.map_err(storage)?;
        Ok(())
    }

    pub(super) async fn consume(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        id: Uuid,
        evidence: &str,
    ) -> Result<(), StackError> {
        let link = self
            .target
            .link
            .as_ref()
            .ok_or(StackError::ProjectIdentityChanged)?;
        let stored:String=sqlx::query_scalar("DELETE FROM hoststackreviews WHERE id=$1 AND actorid=$2 AND credentialid=$3 AND platformid=$4
             AND generation=$5 AND purpose=$6 AND expiresat>clock_timestamp() RETURNING sealedevidence")
             .bind(id).bind(self.caller.actor.value()).bind(self.caller.credential).bind(self.target.platform).bind(link.generation)
             .bind(self.purpose).fetch_optional(&mut **tx).await.map_err(storage)?
             .ok_or_else(|| match self.purpose {
                 "Selection" | "Mapping" | "DataIdentity" => StackError::Conflict("Refresh the Host selection review.".into()),
                 _ => StackError::ProjectIdentityChanged,
             })?;
        if open(self.key, &stored).map_err(storage)? != evidence {
            return Err(StackError::ProjectIdentityChanged);
        }
        Ok(())
    }
}

pub(super) async fn enable_automatic(
    tx: &mut Transaction<'_, Postgres>,
    key: Protector<'_>,
    caller: SourceCaller,
    target: &Target,
    generation: Uuid,
    source: &Capture,
    action: HostDecision,
) -> Result<(), StackError> {
    if !caller.administrator || !action.automatic() {
        return Err(StackError::Forbidden);
    }
    let revision:i64=sqlx::query_scalar("UPDATE hoststacklinks SET grantrevision=grantrevision+1,continuitylost=false,lastempty=NULL WHERE generation=$1 RETURNING grantrevision")
        .bind(generation).fetch_one(&mut **tx).await.map_err(storage)?;
    let id = Uuid::now_v7();
    let scope = Zeroizing::new(
        serde_json::to_string(&(
            action,
            id,
            generation,
            revision,
            caller.actor.value(),
            target.platform,
            &target.daemon,
            target.policy_revision,
            source,
        ))
        .map_err(storage)?,
    );
    sqlx::query("INSERT INTO hoststackdecisions(generation,kind,revision,administratorid,decisionid,sealedscope,pendingactivation) VALUES($1,'Automatic',$2,$3,$4,$5,$6)")
        .bind(generation).bind(revision).bind(caller.actor.value()).bind(id).bind(seal(key,&scope).map_err(storage)?)
        .bind(target.link.is_none()).execute(&mut **tx).await.map_err(storage)?;
    Ok(())
}

pub(super) async fn policy(
    store: &PostgresStackRepository,
    caller: SourceCaller,
    mut target: Target,
    stack: Uuid,
    mut source: Capture,
    action: HostDecision,
    review: Option<Uuid>,
) -> Result<DecisionReview, StackError> {
    if action.administrator() && !caller.administrator {
        return Err(StackError::Forbidden);
    }
    source.verify_scope(action)?;
    let link = target
        .link
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    if source.mapping != link.mapping
        || source.tree != link.tree
        || source.verified_project_mapping.is_some()
    {
        return Err(StackError::ProjectIdentityChanged);
    }
    let project = source
        .project
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?;
    let key = store.protector.as_deref();
    let mut tx = store.pool.begin().await.map_err(storage)?;
    recheck(&mut tx, caller, &target, SourceAction::Change(stack)).await?;
    let revisions = lock(&mut tx, &target, stack, &source.selection).await?;
    let mut effects = vec![];
    if let HostDecision::AdmitRelease(id) = action {
        ensure_access(
            &mut tx,
            caller.actor,
            caller.administrator,
            stack,
            policy::ViewStackReleases::REQUIREMENT,
        )
        .await?;
        if revisions[7] != serde_json::json!(id) {
            return Err(StackError::ProjectIdentityChanged);
        }
        let approved = deployment::confirmed_project(&mut tx, key, link.generation, id).await?;
        if !project.differences_from(&approved).is_empty() {
            return Err(StackError::Conflict("Running settings differ from this release. Review the current containers explicitly.".into()));
        }
        effects.push("Running images, settings and storage match the confirmed release.".into());
    } else if action == HostDecision::Admit {
        if let Some(id) = revisions[7]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
        {
            let approved = deployment::confirmed_project(&mut tx, key, link.generation, id).await?;
            effects.extend(project.differences_from(&approved));
        }
        for m in project.instances.values().filter(|m| !m.one_off) {
            if project
                .images
                .get(&m.service)
                .is_none_or(|(id, _)| id != &m.image_id)
            {
                effects.push(format!(
                    "{} #{} · running image does not match a verified local image",
                    m.service, m.replica
                ));
            }
            if source
                .model
                .as_ref()
                .and_then(|s| s.services.get(&m.service))
                .is_none_or(|service| service.config_hash != m.config_hash)
            {
                effects.push(format!(
                    "{} #{} · configuration differs from the selected Compose files",
                    m.service, m.replica
                ));
            }
        }
    }
    if !project.instances.is_empty() {
        members::inventory(&mut tx, &target, &source).await?;
    }
    let active=sqlx::query_scalar::<_,String>("SELECT containerid FROM hoststackmembers WHERE generation=$1 AND retiredat IS NULL AND NOT suspended ORDER BY containerid FOR UPDATE")
        .bind(link.generation).fetch_all(&mut *tx).await.map_err(storage)?;
    let members = project
        .instances
        .iter()
        .filter(|(_, m)| !m.one_off)
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    let services = source
        .model
        .as_ref()
        .ok_or(StackError::ProjectIdentityChanged)?
        .services
        .keys()
        .cloned()
        .collect();
    if action.administrator() && (active!=members||sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM hoststackholds WHERE generation=$1)
        OR EXISTS(SELECT FROM hoststackdecisions WHERE generation=$1 AND kind=$2 AND revokedat IS NULL)
        OR EXISTS(SELECT FROM hoststackmembers WHERE generation=$1 AND retiredat IS NULL AND suspended)")
        .bind(link.generation).bind(action.purpose()).fetch_one(&mut *tx).await.map_err(storage)?){
        return Err(StackError::Conflict("Resolve held containers and revoke any prior approval for this action first.".into()));
    }
    let registry = images::guard(&mut tx, caller, &source).await?;
    let (links, evidence, _) = if action == HostDecision::Deployment {
        deployment::references(&mut tx, caller, stack, &source).await?
    } else {
        Default::default()
    };
    let intent = Review {
        key,
        caller,
        target: &target,
        stack,
        revisions,
        purpose: action.purpose(),
    };
    let pending = intent
        .check(
            &mut tx,
            review,
            (
                action,
                &source,
                &active,
                &links,
                &evidence.revisions,
                registry,
            ),
        )
        .await?;
    if pending.is_none() {
        match action {
            HostDecision::Automatic | HostDecision::Bounded { .. } => {
                enable_automatic(
                    &mut tx,
                    key,
                    caller,
                    &target,
                    link.generation,
                    &source,
                    action,
                )
                .await?;
            }
            HostDecision::Deployment => {
                let revision:i64=sqlx::query_scalar("UPDATE hoststacklinks SET deploymentrevision=deploymentrevision+1 WHERE generation=$1 RETURNING deploymentrevision")
                    .bind(link.generation).fetch_one(&mut *tx).await.map_err(storage)?;
                let id = Uuid::now_v7();
                let scope = Zeroizing::new(
                    serde_json::to_string(&(
                        action,
                        id,
                        link.generation,
                        revision,
                        caller.actor.value(),
                        target.platform,
                        &target.daemon,
                        target.policy_revision,
                        &source,
                        (&links, registry),
                    ))
                    .map_err(storage)?,
                );
                sqlx::query("INSERT INTO hoststackdecisions(generation,kind,revision,administratorid,decisionid,sealedscope) VALUES($1,$2,$3,$4,$5,$6)")
                    .bind(link.generation).bind(action.purpose()).bind(revision).bind(caller.actor.value()).bind(id).bind(seal(key,&scope).map_err(storage)?)
                    .execute(&mut *tx).await.map_err(storage)?;
            }
            HostDecision::Decline | HostDecision::Admit | HostDecision::AdmitRelease(_) => {
                members::decide(&mut tx, key, &target, &source, &active, action).await?;
            }
        }
        authority::record(
            &mut tx,
            caller,
            stack,
            target.platform,
            link.generation,
            match action {
                HostDecision::Admit => "MembersPending",
                HostDecision::AdmitRelease(_) => "SnapshotMembersPending",
                HostDecision::Decline => "MembersDeclined",
                HostDecision::Automatic | HostDecision::Bounded { .. } => "AutomaticEnabled",
                HostDecision::Deployment => "DeploymentEnabled",
            },
        )
        .await?;
        authority::retain_private_inputs(&mut tx, key, stack, &mut target, &source).await?;
    }
    if let HostDecision::Bounded {
        max_replicas,
        private_network,
        literal,
    } = action
    {
        if max_replicas != 0 {
            effects.push(format!(
                "Allow replicas 1 through {max_replicas} per verified service."
            ));
        }
        if private_network {
            effects.push("Permit a new private default network after an observed empty interval with the same named storage.".into());
        }
        if literal.is_some() {
            effects.push(
                "One additional non-secret environment value at its selected service and key."
                    .into(),
            );
        }
    }
    let expires_at = if let Some(id) = pending {
        if action == HostDecision::Deployment {
            let callers = if source.binds.iter().any(|bind| bind.effective) {
                "Only administrators can deploy this project because it uses host binds."
            } else {
                "Administrators and users with Platform Host Stack Sources, Stack Read, Apply and Deploy Host Stack can deploy. Binding, registry and storage permissions also apply."
            };
            effects.push(callers.into());
            effects.push("Trust everyone who can write to the Docker socket, Compose files, dependencies or bind paths. Coordinate with CLI and CI users before each deployment.".into());
        }
        let model = source
            .model
            .as_ref()
            .ok_or(StackError::ProjectIdentityChanged)?;
        for (name, service) in &model.services {
            effects.push(format!(
                "{name} · {} replicas · {} · {} · pull {}",
                service.replicas,
                service.image,
                service.platform.as_deref().unwrap_or("daemon platform"),
                service.pull_policy
            ));
        }
        for network in model.networks.keys() {
            effects.push(format!("Network · {network}"));
        }
        for volume in model.volumes.keys() {
            effects.push(format!("Volume · {volume}"));
        }
        for link in &links {
            for destination in &link.destinations {
                effects.push(format!(
                    "{} → {destination} · {} binding",
                    link.name, link.scope
                ));
            }
        }
        for (id, m) in &project.instances {
            effects.push(format!(
                "{} #{} · {} · {} · {id}",
                m.service,
                m.replica,
                m.state,
                if m.one_off {
                    "excluded one-off"
                } else if active.contains(id) {
                    "approved"
                } else {
                    "requires review"
                }
            ));
        }
        Some(sqlx::query_scalar("SELECT floor(extract(epoch FROM expiresat))::bigint FROM hoststackreviews WHERE id=$1")
            .bind(id).fetch_one(&mut *tx).await.map_err(storage)?)
    } else {
        None
    };
    let binds = if pending.is_some() {
        std::mem::take(&mut source.binds)
    } else {
        Vec::new()
    };
    let admission = if pending.is_none()
        && matches!(action, HostDecision::Admit | HostDecision::AdmitRelease(_))
    {
        Some((
            members::reservation(
                &mut tx,
                stack,
                target,
                &source,
                Some((caller, action)),
                false,
            )
            .await?,
            source,
        ))
    } else {
        None
    };
    tx.commit().await.map_err(storage)?;
    Ok(DecisionReview {
        admission,
        binds,
        effects,
        expires_at,
        review: pending,
        members,
        services,
    })
}
