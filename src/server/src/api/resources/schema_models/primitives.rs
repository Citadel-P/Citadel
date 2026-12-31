//! Server-owned OpenAPI descriptions of primitives values.
//! Field types and exhaustive conversions keep these descriptions tied to the domain.

use chrono::{DateTime, Utc};

enum_schema!(
    ResourceControlStateSchema,
    "ResourceControlState",
    citadel_primitives::ResourceControlState,
    [Idle, Queued, Processing]
);

enum_schema!(
    AutoUpdateStatusSchema,
    "AutoUpdateStatus",
    citadel_primitives::AutoUpdateStatus,
    [Unknown, UpToDate, UpdateAvailable, Updating, Failed]
);

schema_model! {
    citadel_primitives::auto_update::ImageUpdateRelease =>
    #[derive(serde::Serialize, utoipa::ToSchema)]
    #[serde(rename_all = "camelCase")]
    #[schema(as = ImageUpdateRelease)]
    pub struct ImageUpdateReleaseSchema {
        pub repository: String,
        pub tag: String,
        pub url: String,
    }
}

schema_model! {
    citadel_primitives::auto_update::ImageUpdateTarget =>
    #[derive(serde::Serialize, utoipa::ToSchema)]
    #[serde(rename_all = "camelCase")]
    #[schema(as = ImageUpdateTarget)]
    pub struct ImageUpdateTargetSchema {
        pub os: String,
        pub architecture: String,
        pub variant: Option<String>,
        pub current_version: Option<String>,
        pub available_version: Option<String>,
        pub rebuilt: bool,
        #[schema(value_type = Option<ImageUpdateReleaseSchema>)]
        pub release: Option<citadel_primitives::auto_update::ImageUpdateRelease>,
    }
}

schema_model! {
    citadel_primitives::AutoUpdateState =>
    #[derive(serde::Serialize, utoipa::ToSchema)]
    #[serde(rename_all = "camelCase")]
    #[schema(as = AutoUpdateState)]
    pub struct AutoUpdateStateSchema {
        /// Optional presentation metadata for changed platforms in the saved image check.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schema(value_type = Vec<crate::api::resources::schema_models::primitives::ImageUpdateTargetSchema>, required = false)]
        pub image_details: Vec<citadel_primitives::auto_update::ImageUpdateTarget>,
        pub last_checked_at: DateTime<Utc>,
        #[schema(value_type = crate::api::resources::schema_models::primitives::AutoUpdateStatusSchema)]
        pub status: citadel_primitives::AutoUpdateStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub current_digest: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub remote_digest: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub last_error: Option<String>,
    }
}

enum_schema!(
    WebhookProviderSchema,
    "WebhookProvider",
    citadel_primitives::WebhookProvider,
    [GitHub, GitLab, Generic]
);

enum_schema!(
    WebhookAuthSchemeSchema,
    "WebhookAuthScheme",
    citadel_primitives::WebhookAuthScheme,
    [
        GitHubHmacSha256,
        GitLabSignedToken,
        GitLabLegacyToken,
        BearerToken
    ]
);

schema_model! {
    citadel_primitives::WebhookConfig =>
    #[derive(serde::Serialize, utoipa::ToSchema)]
    #[doc = " Shared webhook wire configuration and defaults."]
    #[serde(default, rename_all = "camelCase")]
    #[schema(as = WebhookConfig)]
    pub struct WebhookConfigSchema {
        pub enabled: bool,
        #[schema(value_type = crate::api::resources::schema_models::primitives::WebhookProviderSchema)]
        pub provider: citadel_primitives::WebhookProvider,
        #[schema(value_type = crate::api::resources::schema_models::primitives::WebhookAuthSchemeSchema)]
        pub auth_scheme: citadel_primitives::WebhookAuthScheme,
        pub secret: Option<String>,
        pub branch_filter: Option<String>,
    }
}

schema_model! {
    citadel_primitives::WebhookPatch =>
    #[derive(serde::Serialize, utoipa::ToSchema)]
    #[doc = " Partial configuration. Defaults belong to creation, never to omitted patch fields."]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    #[schema(as = WebhookPatch)]
    pub struct WebhookPatchSchema {
        #[serde(default, skip_serializing)]
        #[schema(read_only)]
        pub has_secret: Option<bool>,
        #[serde(default, skip_serializing_if = "citadel_primitives::FieldUpdate::is_missing")]
        # [schema (value_type = bool, required = false)]
        pub enabled: citadel_primitives::FieldUpdate<bool>,
        #[serde(default, skip_serializing_if = "citadel_primitives::FieldUpdate::is_missing")]
        # [schema (value_type = crate::api::resources::schema_models::primitives::WebhookProviderSchema, required = false)]
        pub provider: citadel_primitives::FieldUpdate<citadel_primitives::WebhookProvider>,
        #[serde(default, skip_serializing_if = "citadel_primitives::FieldUpdate::is_missing")]
        # [schema (value_type = crate::api::resources::schema_models::primitives::WebhookAuthSchemeSchema, required = false)]
        pub auth_scheme: citadel_primitives::FieldUpdate<citadel_primitives::WebhookAuthScheme>,
        #[serde(default, skip_serializing_if = "citadel_primitives::FieldUpdate::is_missing")]
        # [schema (value_type = Option < String >, required = false)]
        pub secret: citadel_primitives::FieldUpdate<Option<String>>,
        #[serde(default, skip_serializing_if = "citadel_primitives::FieldUpdate::is_missing")]
        # [schema (value_type = Option < String >, required = false)]
        pub branch_filter: citadel_primitives::FieldUpdate<Option<String>>,
    }
}

enum_schema!(
    ResourceTypeSchema,
    "ResourceType",
    citadel_primitives::ResourceType,
    [
        Platform,
        Deployment,
        Stack,
        Registry,
        GitRepository,
        Credential,
        Alert,
        AlertChannel,
        User,
        Team,
        Role,
        Binding,
        Tag,
        Script,
        License,
        BackupRepository,
        BackupPolicy,
        Volume,
        Build,
        BuildAgentPool,
        SwarmService,
        ServiceAccount,
        Dashboard
    ]
);

enum_schema!(
    PermissionLevelSchema,
    "PermissionLevel",
    citadel_primitives::PermissionLevel,
    [None, Read, Write, Execute]
);

impl Default for WebhookConfigSchema {
    fn default() -> Self {
        citadel_primitives::WebhookConfig::default().into()
    }
}

enum_schema!(
    PlatformStatusSchema,
    "PlatformStatus",
    citadel_primitives::PlatformStatus,
    [Offline, Online, Disabled, Maintenance]
);

enum_schema!(
    UpdateBehaviorSchema,
    "UpdateBehavior",
    citadel_primitives::UpdateBehavior,
    [Disabled, Notify, AutoDeploy]
);

/// Describe the shared vocabulary directly, without a second variant list.
pub struct JobCategorySchema;
impl utoipa::ToSchema for JobCategorySchema {
    fn name() -> std::borrow::Cow<'static, str> {
        "JobCategory".into()
    }
}
impl utoipa::PartialSchema for JobCategorySchema {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::schema::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::String)
            .enum_values(Some(citadel_primitives::JobCategory::ALL.iter().map(
                |category| serde_json::to_value(category).expect("closed vocabulary serializes"),
            )))
            .into()
    }
}

schema_model! {
    citadel_primitives::environment::EnvironmentImport =>
    #[derive(utoipa::ToSchema)]
    #[schema(rename_all = "camelCase")]
    #[schema(as = EnvironmentImport)]
    pub struct EnvironmentImportSchema {
        pub name: String,
        pub value: String,
        pub secret: bool,
        #[schema(required=false)]
        pub inherited_revision: Option<String>,
    }
}

schema_model! {
    citadel_primitives::file_binding::FileBinding =>
    #[derive(serde::Serialize, utoipa::ToSchema)]
    #[schema(as = FileBinding)]
    #[serde(rename_all="camelCase")]
    pub struct FileBindingSchema {
        pub name: String,
        pub binding_id: uuid::Uuid,
        pub scope: String,
        pub kind: String,
        pub secret_ref: Option<uuid::Uuid>,
        #[schema(required=false)]
        pub destinations: Vec<String>,
    }
}

schema_model! {
    citadel_primitives::config_file::ConfigFile =>
    #[derive(utoipa::ToSchema)]
    #[schema(as = ConfigFile)]
    pub struct ConfigFileSchema {
        pub path:String,
        pub target:String,
        #[schema(value_type=Option<Vec<FileBindingSchema>>)]
        pub bindings:Option<Vec<citadel_primitives::file_binding::FileBinding>>,
        pub revision:Option<uuid::Uuid>,
        pub content:Option<String>,
    }
}
