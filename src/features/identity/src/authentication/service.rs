use super::login_throttle::LoginThrottle;
use super::*;

mod setup;

pub const MAXIMUM_SESSIONS_PER_USER: i64 = 10;

#[derive(Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

pub struct IdentityService {
    store: Arc<dyn IdentityStore>,
    passwords: Arc<CredentialWork>,
    tokens: Arc<dyn SessionTokenCodec>,
    service_account_tokens: Arc<dyn ServiceAccountTokenCodec>,
    entitlements: Arc<dyn EntitlementService>,
    clock: Arc<dyn Clock>,
    access_token_lifetime: Duration,
    refresh_token_lifetime: Duration,
    password_policy: PasswordPolicy,
    setup_policy: SetupPolicy,
    shared_user_ids: std::collections::HashSet<Uuid>,
    setup_changes: tokio::sync::watch::Sender<()>,
    login_throttle: LoginThrottle,
    last_used_tracker: Arc<dyn ServiceAccountLastUsedTracker>,
}

impl IdentityService {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn new(
        store: Arc<dyn IdentityStore>,
        passwords: Arc<CredentialWork>,
        tokens: Arc<dyn SessionTokenCodec>,
        service_account_tokens: Arc<dyn ServiceAccountTokenCodec>,
        entitlements: Arc<dyn EntitlementService>,
        clock: Arc<dyn Clock>,
        last_used_tracker: Arc<dyn ServiceAccountLastUsedTracker>,
        access_token_lifetime: Duration,
        refresh_token_lifetime: Duration,
    ) -> Self {
        Self {
            store,
            passwords,
            tokens,
            service_account_tokens,
            entitlements,
            clock,
            access_token_lifetime,
            refresh_token_lifetime,
            password_policy: PasswordPolicy::default(),
            setup_policy: SetupPolicy::default(),
            shared_user_ids: Default::default(),
            setup_changes: tokio::sync::watch::channel(()).0,
            login_throttle: LoginThrottle::default(),
            last_used_tracker,
        }
    }

    #[must_use]
    pub fn with_password_policy(mut self, policy: PasswordPolicy) -> Self {
        self.password_policy = policy;
        self
    }

    /// Deployment-owned restrictions for public, shared human accounts.
    #[must_use]
    pub fn with_shared_user_ids(mut self, user_ids: impl IntoIterator<Item = Uuid>) -> Self {
        self.shared_user_ids = user_ids.into_iter().collect();
        self
    }

    pub fn is_shared_user(&self, user_id: Uuid) -> bool {
        self.shared_user_ids.contains(&user_id)
    }

    pub(crate) fn require_personal_security(&self, user_id: Uuid) -> Result<(), IdentityError> {
        if self.is_shared_user(user_id) {
            Err(IdentityError::Forbidden)
        } else {
            Ok(())
        }
    }

    pub fn password_policy(&self) -> PasswordPolicy {
        self.password_policy
    }

    pub async fn setup_status(&self) -> Result<SetupStatus, IdentityError> {
        Ok(SetupStatus {
            requires_setup: self.store.setup_required().await?,
            password_minimum_length: self.password_policy.minimum_length(),
            password_maximum_length: MAXIMUM_PASSWORD_CHARACTERS,
            update_checks_enabled: self.setup_policy.update_checks_allowed,
            update_checks_allowed: self.setup_policy.update_checks_allowed,
            mfa_policy: self.setup_policy.minimum_mfa_policy,
            minimum_mfa_policy: self.setup_policy.minimum_mfa_policy,
        })
    }

    pub async fn initialize(
        &self,
        request: InitializeCitadel,
        metadata: SessionMetadata,
    ) -> Result<(LoginOutcome, SessionTokens), IdentityError> {
        let user = self.initialize_user(request).await?;
        let session = self.issue_session(&user, metadata).await?;
        Ok((
            LoginOutcome {
                access_token: Some(session.access_token.clone()),
                next_step: LoginNextStep::Completed,
            },
            session,
        ))
    }

    pub async fn initialize_user(
        &self,
        request: InitializeCitadel,
    ) -> Result<UserAuthentication, IdentityError> {
        self.initialize_user_in_mode(request, crate::SetupInitializationMode::Interactive)
            .await
    }

    pub async fn initialize_user_in_mode(
        &self,
        request: InitializeCitadel,
        mode: crate::SetupInitializationMode,
    ) -> Result<UserAuthentication, IdentityError> {
        self.validate_setup_choices(request.update_checks_enabled, request.mfa_policy)?;
        let settings = SetupChoices {
            update_checks_enabled: request.update_checks_enabled.unwrap_or(true),
            update_check_interval_hours: 6,
            mfa_policy: request.mfa_policy.unwrap_or_default(),
        };
        validate_name(&request.name)?;
        validate_email(&request.email)?;
        self.password_policy.validate(
            &request.password,
            Some(&request.name),
            Some(&request.email),
        )?;
        let now = self.clock.now();
        let administrator = User::new(
            request.name.trim().to_owned(),
            request.email.trim().to_ascii_lowercase(),
            Some(self.hash_password(request.password).await?),
            ActorId::new(Uuid::now_v7()),
            ActorId::new(SYSTEM_ACTOR_ID),
            now,
        );
        let user = self
            .store
            .initialize_administrator(&administrator, mode, settings)
            .await?;
        self.setup_changes.send_replace(());
        Ok(user)
    }

    pub async fn login(
        &self,
        request: Login,
        metadata: SessionMetadata,
    ) -> Result<(LoginOutcome, SessionTokens), IdentityError> {
        let user = self.authenticate_local(request).await?;
        let session = self.issue_session(&user, metadata).await?;
        Ok((
            LoginOutcome {
                access_token: Some(session.access_token.clone()),
                next_step: LoginNextStep::Completed,
            },
            session,
        ))
    }

    pub async fn authenticate_local(
        &self,
        request: Login,
    ) -> Result<UserAuthentication, IdentityError> {
        if request.email_or_name.trim().is_empty()
            || request.password.chars().count() > MAXIMUM_PASSWORD_CHARACTERS
        {
            return Err(IdentityError::InvalidCredentials);
        }
        let user = self
            .store
            .find_user_for_login(request.email_or_name.trim())
            .await?;
        let throttle_key = LoginThrottle::key(
            user.as_ref().map(|user| user.user_id),
            &request.email_or_name,
        );
        if !self.login_throttle.admit(throttle_key, self.clock.now()) {
            return Err(IdentityError::RateLimited);
        }
        let hash = user
            .as_ref()
            .and_then(|user| user.password_hash.clone())
            .unwrap_or_else(|| self.passwords.dummy_hash());
        let password_valid = self.verify_password(request.password, hash).await?;
        let user = user
            .filter(|user| user.enabled && user.password_hash.is_some())
            .ok_or(IdentityError::InvalidCredentials)?;
        if !password_valid {
            return Err(IdentityError::InvalidCredentials);
        }
        self.login_throttle.succeeded(throttle_key);
        Ok(user)
    }

    pub async fn current_local_user(
        &self,
        user_id: Uuid,
        password: &str,
    ) -> Result<UserAuthentication, IdentityError> {
        let user = self
            .store
            .load_user_by_id(user_id)
            .await?
            .filter(|user| user.enabled)
            .ok_or(IdentityError::NotFound)?;
        let Some(password_hash) = user.password_hash.clone() else {
            return Err(IdentityError::Validation(
                "This account does not have a local password credential.".to_owned(),
            ));
        };
        if password.chars().count() > MAXIMUM_PASSWORD_CHARACTERS
            || !self
                .verify_password(password.to_owned(), password_hash)
                .await?
        {
            return Err(IdentityError::Validation(
                "Current password is incorrect.".to_owned(),
            ));
        }
        Ok(user)
    }

    pub async fn load_user_for_authentication(
        &self,
        user_id: Uuid,
    ) -> Result<UserAuthentication, IdentityError> {
        self.store
            .load_user_by_id(user_id)
            .await?
            .filter(|user| user.enabled)
            .ok_or(IdentityError::InvalidCredentials)
    }

    pub async fn load_user_by_id(
        &self,
        user_id: Uuid,
    ) -> Result<UserAuthentication, IdentityError> {
        self.store
            .load_user_by_id(user_id)
            .await?
            .ok_or(IdentityError::NotFound)
    }

    pub async fn refresh(
        &self,
        refresh_token: &str,
        metadata: SessionMetadata,
    ) -> Result<SessionTokens, IdentityError> {
        let claims = self
            .tokens
            .decode_refresh(refresh_token)
            .map_err(|_| IdentityError::InvalidCredentials)?;
        let now = self.clock.now();
        if claims.expires_at <= now {
            return Err(IdentityError::InvalidCredentials);
        }
        let user = self
            .store
            .load_session_user(claims.session_id, now)
            .await?
            .filter(|user| user.enabled)
            .ok_or(IdentityError::InvalidCredentials)?;
        if !self
            .store
            .touch_session(claims.session_id, now, &metadata)
            .await?
        {
            return Err(IdentityError::InvalidCredentials);
        }
        let access = self.tokens.encode_access(&AccessTokenClaims {
            script_attempt_id: None,
            session_id: Some(claims.session_id),
            subject_id: user.user_id,
            actor_id: user.actor_id,
            principal_type: AuthenticatedPrincipalType::User,
            issued_at: now,
            expires_at: now + self.access_token_lifetime,
            script_run_id: None,
        })?;
        Ok(SessionTokens {
            access_token: access,
            refresh_token: refresh_token.to_owned(),
            refresh_expires_at: claims.expires_at,
        })
    }

    pub async fn logout(&self, refresh_token: Option<&str>) -> Result<(), IdentityError> {
        if let Some(token) = refresh_token
            && let Ok(claims) = self.tokens.decode_refresh(token)
        {
            self.store.delete_session(claims.session_id).await?;
        }
        Ok(())
    }

    pub async fn resolve_current_session(
        &self,
        user_id: Uuid,
        refresh_token: Option<&str>,
    ) -> Result<Option<Uuid>, IdentityError> {
        let Some(refresh_token) = refresh_token else {
            return Ok(None);
        };
        let Ok(claims) = self.tokens.decode_refresh(refresh_token) else {
            return Ok(None);
        };
        let now = self.clock.now();
        if claims.expires_at <= now {
            return Ok(None);
        }
        self.store
            .active_session_id(claims.session_id, user_id, now)
            .await
    }

    pub async fn list_active_sessions(
        &self,
        user_id: Uuid,
    ) -> Result<Vec<UserSessionRecord>, IdentityError> {
        self.store
            .list_active_sessions(user_id, self.clock.now())
            .await
    }

    pub async fn revoke_owned_session(
        &self,
        session_id: Uuid,
        user_id: Uuid,
        current_session_id: Option<Uuid>,
        actor_id: ActorId,
        revoked_at: DateTime<Utc>,
    ) -> Result<bool, IdentityError> {
        self.store
            .delete_owned_session(
                session_id,
                user_id,
                current_session_id,
                actor_id,
                revoked_at,
            )
            .await
    }

    pub async fn revoke_other_sessions(
        &self,
        user_id: Uuid,
        current_session_id: Uuid,
        actor_id: ActorId,
    ) -> Result<Option<i64>, IdentityError> {
        self.store
            .delete_other_sessions(user_id, current_session_id, self.clock.now(), actor_id)
            .await
    }

    pub async fn authenticate_bearer(&self, token: &str) -> Result<ActorPrincipal, IdentityError> {
        Ok(self.authenticate_bearer_context(token).await?.principal)
    }

    pub async fn authenticate_bearer_context(
        &self,
        token: &str,
    ) -> Result<AuthenticatedBearer, IdentityError> {
        if token.starts_with("cit_sa_") {
            return Ok(AuthenticatedBearer {
                principal: self.authenticate_service_account(token).await?,
                browser_session: None,
                script_run_id: None,
            });
        }
        self.authenticate_claims(self.decode_access_claims(token)?)
            .await
    }

    /// Subscribe using the verified token identity before reading live session
    /// and role state. Callers must check the watch before using the result.
    pub async fn authenticate_watched_bearer(
        &self,
        token: &str,
    ) -> Result<
        (
            AuthenticatedBearer,
            Option<tokio::sync::watch::Receiver<Uuid>>,
        ),
        IdentityError,
    > {
        // Service tokens have no signed actor claim. Use the same live
        // validation as HTTP and leave browser-only policy to the caller.
        if token.starts_with("cit_sa_") {
            return Ok((self.authenticate_bearer_context(token).await?, None));
        }
        let claims = self.decode_access_claims(token)?;
        let changes = self.authorization_changes(claims.actor_id);
        let auth = self.authenticate_claims(claims).await?;
        Ok((auth, changes))
    }

    fn decode_access_claims(&self, token: &str) -> Result<AccessTokenClaims, IdentityError> {
        let claims = self
            .tokens
            .decode_access(token)
            .map_err(|_| IdentityError::InvalidCredentials)?;
        if claims.expires_at <= self.clock.now() {
            return Err(IdentityError::InvalidCredentials);
        }
        Ok(claims)
    }

    async fn authenticate_claims(
        &self,
        claims: AccessTokenClaims,
    ) -> Result<AuthenticatedBearer, IdentityError> {
        let guard = if let Some(run) = claims.script_run_id {
            BearerGuard::Script {
                run,
                attempt: claims
                    .script_attempt_id
                    .ok_or(IdentityError::InvalidCredentials)?,
            }
        } else if claims.principal_type == AuthenticatedPrincipalType::User {
            BearerGuard::Browser {
                session: claims.session_id.ok_or(IdentityError::InvalidCredentials)?,
                now: self.clock.now(),
            }
        } else {
            return Err(IdentityError::InvalidCredentials);
        };
        let principal = self
            .store
            .load_principal(
                claims.actor_id,
                claims.subject_id,
                claims.principal_type,
                guard,
            )
            .await?
            .filter(|principal| principal.actor_id == claims.actor_id)
            .ok_or(IdentityError::InvalidCredentials)?;
        Ok(AuthenticatedBearer {
            browser_session: claims
                .session_id
                .filter(|_| claims.script_run_id.is_none())
                .map(|id| (id, claims.expires_at.timestamp())),
            principal,
            script_run_id: claims.script_run_id,
        })
    }

    pub async fn ensure_run_as_allowed(
        &self,
        caller: &ActorPrincipal,
        run_as_actor_id: ActorId,
    ) -> Result<ActorPrincipal, IdentityError> {
        let target = self
            .store
            .load_run_as_principal(run_as_actor_id)
            .await?
            .ok_or_else(|| {
                IdentityError::Validation(
                    "The run-as identity is unavailable or disabled.".to_owned(),
                )
            })?;
        if target.principal_type == AuthenticatedPrincipalType::ServiceAccount
            && !self.entitlements.custom_access_control_enabled().await?
        {
            return Err(IdentityError::LicenseRequired("CustomAccessControl"));
        }
        if caller.is_administrator() || caller.actor_id == run_as_actor_id {
            return Ok(target);
        }
        if target.principal_type != AuthenticatedPrincipalType::ServiceAccount {
            return Err(IdentityError::Forbidden);
        }
        self.authorize_resource(
            caller,
            ResourceType::ServiceAccount,
            target.subject_id,
            PermissionLevel::Read,
            Some(SpecificPermission::Use),
        )
        .await?;
        Ok(target)
    }

    pub async fn execution_principal(
        &self,
        actor_id: ActorId,
    ) -> Result<ActorPrincipal, IdentityError> {
        let principal = self
            .store
            .load_run_as_principal(actor_id)
            .await?
            .ok_or_else(|| {
                IdentityError::Validation(
                    "The run-as identity is unavailable or disabled.".to_owned(),
                )
            })?;
        if principal.principal_type == AuthenticatedPrincipalType::ServiceAccount
            && !self.entitlements.custom_access_control_enabled().await?
        {
            return Err(IdentityError::LicenseRequired("CustomAccessControl"));
        }
        Ok(principal)
    }

    pub async fn issue_script_access_token(
        &self,
        run_as_actor_id: ActorId,
        script_run_id: Uuid,
        script_attempt_id: Uuid,
        lifetime: Duration,
    ) -> Result<String, IdentityError> {
        let target = self
            .store
            .load_run_as_principal(run_as_actor_id)
            .await?
            .ok_or_else(|| {
                IdentityError::Validation(
                    "The run-as identity is unavailable or disabled.".to_owned(),
                )
            })?;
        if target.principal_type == AuthenticatedPrincipalType::ServiceAccount
            && !self.entitlements.custom_access_control_enabled().await?
        {
            return Err(IdentityError::LicenseRequired("CustomAccessControl"));
        }
        let issued_at = self.clock.now();
        self.tokens.encode_access(&AccessTokenClaims {
            session_id: None,
            subject_id: target.subject_id,
            actor_id: target.actor_id,
            principal_type: target.principal_type,
            issued_at,
            expires_at: issued_at + lifetime,
            script_run_id: Some(script_run_id),
            script_attempt_id: Some(script_attempt_id),
        })
    }

    async fn authenticate_service_account(
        &self,
        token: &str,
    ) -> Result<ActorPrincipal, IdentityError> {
        if !self.entitlements.custom_access_control_enabled().await? {
            return Err(IdentityError::InvalidCredentials);
        }
        let (credential_id, supplied_hash) = self
            .service_account_tokens
            .parse_and_hash(token)
            .ok_or(IdentityError::InvalidCredentials)?;
        let credential = self
            .store
            .load_service_account_credential(credential_id)
            .await?
            .filter(|credential| service_account_credential_is_usable(credential, self.clock.now()))
            .ok_or(IdentityError::InvalidCredentials)?;
        if credential.secret_hash.ct_eq(&supplied_hash).unwrap_u8() != 1 {
            return Err(IdentityError::InvalidCredentials);
        }
        let principal = ActorPrincipal {
            subject_id: credential.service_account_id,
            actor_id: credential.actor_id,
            name: credential.name,
            principal_type: AuthenticatedPrincipalType::ServiceAccount,
            credential_id: Some(credential.credential_id),
            roles: credential.roles,
        };
        self.last_used_tracker
            .track(credential_id, self.clock.now());
        Ok(principal)
    }

    /// Typed resource authorization over the existing actor/team/role/ACL resolver.
    /// The administrator bypass previously performed by inbound helpers lives here.
    pub async fn require_resource<P: citadel_primitives::PermissionPolicy>(
        &self,
        principal: &ActorPrincipal,
        id: Uuid,
    ) -> Result<(), IdentityError> {
        if principal.is_administrator() {
            return Ok(());
        }
        let required = P::REQUIREMENT;
        self.authorize_resource(
            principal,
            required.resource_type,
            id,
            required.level,
            required.specific,
        )
        .await
    }

    /// Scope checks retain the enabled-actor snapshot and global-role semantics.
    pub async fn require_scope<P: citadel_primitives::PermissionPolicy>(
        &self,
        principal: &ActorPrincipal,
    ) -> Result<(), IdentityError> {
        let required = P::REQUIREMENT;
        self.authorize(
            principal,
            required.resource_type,
            required.level,
            required.specific,
        )
        .await
    }

    pub async fn authorize(
        &self,
        principal: &ActorPrincipal,
        resource_type: ResourceType,
        level: PermissionLevel,
        specific: Option<SpecificPermission>,
    ) -> Result<(), IdentityError> {
        let snapshot = self
            .store
            .authorization_snapshot(principal.actor_id)
            .await?;
        if snapshot.permits(resource_type, level, specific) {
            Ok(())
        } else {
            Err(IdentityError::Forbidden)
        }
    }

    pub fn authorization_changes(
        &self,
        actor_id: ActorId,
    ) -> Option<tokio::sync::watch::Receiver<Uuid>> {
        self.store.authorization_changes(actor_id)
    }

    pub async fn platform_security_delegation_enabled(&self) -> Result<bool, IdentityError> {
        self.entitlements.custom_access_control_enabled().await
    }

    pub async fn can_manage_platform_security(
        &self,
        principal: &ActorPrincipal,
        platform: Uuid,
    ) -> Result<bool, IdentityError> {
        if principal.is_administrator() {
            return Ok(true);
        }
        if !principal.is_human() {
            return Ok(false);
        }
        let granted = self
            .store
            .resource_permission(principal.actor_id, ResourceType::Platform, platform)
            .await?
            .is_some_and(|grant| grant.allows(crate::permissions::MANAGE_PLATFORM_SECURITY));
        if !granted {
            return Ok(false);
        }
        self.entitlements.custom_access_control_enabled().await
    }

    pub async fn permissions_for_resources(
        &self,
        principal: &ActorPrincipal,
        resource_type: ResourceType,
        ids: &[Uuid],
    ) -> Result<std::collections::BTreeMap<Uuid, Option<PermissionGrant>>, IdentityError> {
        self.store
            .resource_permissions(principal.actor_id, resource_type, ids)
            .await
    }

    pub async fn authorization_snapshot(
        &self,
        principal: &ActorPrincipal,
    ) -> Result<AuthorizationSnapshot, IdentityError> {
        self.store.authorization_snapshot(principal.actor_id).await
    }

    pub async fn global_permission(
        &self,
        principal: &ActorPrincipal,
        resource_type: ResourceType,
    ) -> Result<Option<PermissionGrant>, IdentityError> {
        let snapshot = self
            .store
            .authorization_snapshot(principal.actor_id)
            .await?;
        Ok(snapshot
            .enabled
            .then(|| {
                snapshot
                    .direct_and_team_permissions
                    .into_iter()
                    .find(|grant| grant.resource_type == resource_type)
            })
            .flatten())
    }

    pub async fn permission_for_resource(
        &self,
        principal: &ActorPrincipal,
        resource_type: ResourceType,
        resource_id: Uuid,
    ) -> Result<Option<PermissionGrant>, IdentityError> {
        self.store
            .resource_permission(principal.actor_id, resource_type, resource_id)
            .await
    }

    pub async fn authorize_resource(
        &self,
        principal: &ActorPrincipal,
        resource_type: ResourceType,
        resource_id: Uuid,
        level: PermissionLevel,
        specific: Option<SpecificPermission>,
    ) -> Result<(), IdentityError> {
        if self
            .store
            .authorization_snapshot(principal.actor_id)
            .await?
            .permits(resource_type, level, specific)
        {
            return Ok(());
        }
        let permission = self
            .store
            .resource_permission(principal.actor_id, resource_type, resource_id)
            .await?;
        if permission.is_some_and(|grant| {
            grant.level.grants(level)
                && specific.is_none_or(|permission| grant.has_specific(permission))
        }) {
            Ok(())
        } else {
            Err(IdentityError::Forbidden)
        }
    }

    pub async fn issue_session(
        &self,
        user: &UserAuthentication,
        metadata: SessionMetadata,
    ) -> Result<SessionTokens, IdentityError> {
        let prepared = self.prepare_session(user, metadata)?;
        self.persist_prepared_session(&prepared).await?;
        Ok(prepared.tokens)
    }

    pub fn prepare_session(
        &self,
        user: &UserAuthentication,
        metadata: SessionMetadata,
    ) -> Result<PreparedSession, IdentityError> {
        let now = self.clock.now();
        let expires_at = now + self.refresh_token_lifetime;
        let session_id = Uuid::now_v7();
        let access_token = self.tokens.encode_access(&AccessTokenClaims {
            script_attempt_id: None,
            session_id: Some(session_id),
            subject_id: user.user_id,
            actor_id: user.actor_id,
            principal_type: AuthenticatedPrincipalType::User,
            issued_at: now,
            expires_at: now + self.access_token_lifetime,
            script_run_id: None,
        })?;
        let refresh_token = self.tokens.encode_refresh(&RefreshTokenClaims {
            session_id,
            issued_at: now,
            expires_at,
        })?;
        Ok(PreparedSession {
            session: NewSession {
                id: session_id,
                user_id: user.user_id,
                created_at: now,
                expires_at,
                metadata,
            },
            tokens: SessionTokens {
                access_token,
                refresh_token,
                refresh_expires_at: expires_at,
            },
            expected_password_hash: user.password_hash.clone(),
        })
    }

    /// Replace an existing browser session without extending its absolute lifetime.
    pub async fn prepare_session_replacement(
        &self,
        user: &UserAuthentication,
        session_id: Uuid,
    ) -> Result<PreparedSession, IdentityError> {
        let original = self
            .store
            .list_active_sessions(user.user_id, self.clock.now())
            .await?
            .into_iter()
            .find(|session| session.id == session_id)
            .ok_or(IdentityError::InvalidCredentials)?;
        let mut prepared = self.prepare_session(
            user,
            SessionMetadata {
                user_agent: original.user_agent,
                ip_address: original.ip_address,
            },
        )?;
        prepared.session.created_at = original.created_at;
        prepared.session.expires_at = original.expires_at;
        prepared.tokens.refresh_expires_at = original.expires_at;
        prepared.tokens.refresh_token = self.tokens.encode_refresh(&RefreshTokenClaims {
            session_id: prepared.session.id,
            issued_at: original.created_at,
            expires_at: original.expires_at,
        })?;
        Ok(prepared)
    }

    pub async fn persist_prepared_session(
        &self,
        prepared: &PreparedSession,
    ) -> Result<(), IdentityError> {
        self.store
            .create_session(
                &prepared.session,
                prepared.expected_password_hash.as_deref(),
                MAXIMUM_SESSIONS_PER_USER,
            )
            .await
    }

    pub(crate) async fn hash_password(&self, password: String) -> Result<String, IdentityError> {
        self.passwords.hash_password(password).await
    }

    pub(crate) async fn verify_password(
        &self,
        password: String,
        encoded_hash: String,
    ) -> Result<bool, IdentityError> {
        self.passwords.verify_password(password, encoded_hash).await
    }
}

pub(super) fn service_account_credential_is_usable(
    credential: &ServiceAccountCredential,
    now: DateTime<Utc>,
) -> bool {
    credential.enabled
        && credential.revoked_at.is_none()
        && credential.archived_at.is_none()
        && credential
            .expires_at
            .is_none_or(|expires_at| expires_at > now)
}

pub fn validate_name(name: &str) -> Result<(), IdentityError> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    {
        return Err(IdentityError::Validation(
            "Name must use 1 to 100 letters, numbers, hyphens, or underscores.".to_owned(),
        ));
    }
    Ok(())
}

pub fn validate_email(email: &str) -> Result<(), IdentityError> {
    if email.trim().parse::<EmailAddress>().is_err() {
        return Err(IdentityError::Validation(
            "Email must be a valid address.".to_owned(),
        ));
    }
    Ok(())
}

#[must_use]
pub fn token_digest(secret: &[u8]) -> [u8; 32] {
    Sha256::digest(secret).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_account_status_prevents_suspended_credentials() {
        let now = Utc::now();
        let mut credential = ServiceAccountCredential {
            credential_id: Uuid::now_v7(),
            service_account_id: Uuid::now_v7(),
            actor_id: ActorId::new(Uuid::now_v7()),
            name: "ci".to_owned(),
            secret_hash: [0; 32],
            expires_at: None,
            revoked_at: None,
            archived_at: None,
            enabled: true,
            roles: Vec::new(),
        };
        assert!(service_account_credential_is_usable(&credential, now));
        credential.enabled = false;
        assert!(!service_account_credential_is_usable(&credential, now));
    }
}
