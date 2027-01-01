use serde::{Deserialize, Serialize};
macro_rules! database_string_enum {
    ($(#[$metadata:meta])* pub enum $name:ident { $($(#[$variant_metadata:meta])* $variant:ident),+ $(,)? }) => {
        $(#[$metadata])*
        pub enum $name {
            $($(#[$variant_metadata])* $variant),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            #[must_use]
            pub const fn as_database_str(self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($variant)),+
                }
            }

            #[must_use]
            pub fn from_database_str(value: &str) -> Option<Self> {
                match value {
                    $(stringify!($variant) => Some(Self::$variant)),+,
                    _ => None,
                }
            }
        }
    };
}
database_string_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum ActivityStatus {
        Success,
        Failure,
        Warning,
        Information,
    }
}

database_string_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum ActivityResourceType {
        Platform,
        Credential,
        Binding,
        Registry,
        Deployment,
        Stack,
        AlertRule,
        GitRepository,
        OidcProvider,
        Script,
        User,
        Team,
        Role,
        License,
        Updates,
        Instance,
        Build,
        BuildAgentPool,
        Volume,
        BackupPolicy,
        SwarmService,
        Workflow,
        Dashboard,
        ServiceAccount,
    }
}

database_string_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub enum ActivityEventType {
        UpdateDiscovered,
        UpdateChecksChanged,
        AgentUpdate,
        AgentUpdateScheduleChanged,
        UpdateScheduleFinished,
        InstanceUpdateStarted,
        InstanceUpdateCompleted,
        InstanceUpdateFailed,
        InstanceUpdatePostponed,
        InstanceUpdateRecovered,

        DeploymentSecurityOverridesChanged,
        DeploymentRuntimeFindingsChanged,
        DeploymentCreated,
        DeploymentDuplicated,
        DeploymentUpdated,
        DeploymentRenamed,
        DeploymentDeleted,
        DeploymentStarted,
        DeploymentStopped,
        DeploymentPaused,
        DeploymentApplied,
        DeploymentPolicyEvaluated,
        DeploymentOperationRejected,
        DeploymentDegraded,
        DeploymentAdopted,
        PlatformCreated,
        PlatformDeleted,
        PlatformConnected,
        PlatformDisconnected,
        PlatformAvailabilityChanged,
        PlatformRenamed,
        PlatformLimitExceptionChanged,
        PlatformProtectionsChanged,
        PlatformNodeAgentLifecycle,
        CredentialChanged,
        BindingChanged,
        StackBindingChanged,
        DeploymentBindingChanged,
        SwarmServiceBindingChanged,
        RegistryCreated,
        RegistryRenamed,
        RegistryUpdated,
        RegistryDeleted,
        AlertRuleCreated,
        AlertRuleUpdated,
        AlertRuleDeleted,
        AlertRuleRenamed,
        GitRepoCreated,
        GitRepoUpdated,
        GitRepoDeleted,
        GitRepoRenamed,
        GitRepoPulled,
        GitRepoCloned,
        GitRepoWebhookReceived,
        OidcProviderCreated,
        OidcProviderUpdated,
        OidcProviderRenamed,
        OidcProviderDeleted,
        ScriptCreated,
        ScriptUpdated,
        ScriptRenamed,
        ScriptDeleted,
        ScriptRunQueued,
        ScriptRunStarted,
        ScriptRunCleanupResolved,
        ScriptRunSucceeded,
        ScriptRunFailed,
        ScriptRunTimedOut,
        ScriptRunCancelled,
        ScriptRunRejected,
        ScriptWebhookReceived,
        StackSecurityOverridesChanged,
        StackRuntimeFindingsChanged,
        StackCreated,
        StackDuplicated,
        StackUpdated,
        StackRenamed,
        StackDeleted,
        StackStarted,
        StackStopped,
        StackPaused,
        StackApplied,
        StackRollback,
        StackPolicyEvaluated,
        StackOperationUnconfirmed,
        StackOperationRejected,
        StackDegraded,
        StackDriftDetected,
        StackDriftResolved,
        StackReconciliationAttempted,
        StackGitUpdateAvailable,
        StackGitAutoUpdated,
        StackGitAutoDeployFailed,
        StackImported,
        StackWebhookReceived,
        InstanceConfigurationUpdated,
        InstanceToolChanged,
        InstanceRestarted,
        InstallationSettingsUpdated,
        InitialAdministratorCreated,
        UserProfileUpdated,
        UserPreferencesUpdated,
        UserPasswordChanged,
        UserSessionRevoked,
        UserOtherSessionsRevoked,
        UserMfaEnabled,
        UserMfaDisabled,
        UserMfaVerificationFailed,
        UserMfaRecoveryCodeUsed,
        UserMfaRecoveryCodesRegenerated,
        UserMfaResetByAdministrator,
        UserCreated,
        UserUpdated,
        UserRenamed,
        UserDeleted,
        TeamCreated,
        TeamUpdated,
        TeamRenamed,
        TeamDeleted,
        RoleCreated,
        RoleUpdated,
        RoleRenamed,
        RoleDeleted,
        LicenseInstalled,
        LicenseReplaced,
        LicenseRemoved,
        LicenseEnteredGracePeriod,
        LicenseExpired,
        LicenseValidationFailed,
        VolumeContentDownloaded,
        BuildCreated,
        BuildUpdated,
        BuildRenamed,
        BuildDeleted,
        BuildRunQueued,
        BuildRunStarted,
        BuildRunSucceeded,
        BuildRunFailed,
        BuildRunTimedOut,
        BuildRunCleanupResolved,
        BuildRunCancelled,
        BuildWebhookReceived,
        BuildAgentPoolCreated,
        BuildAgentPoolUpdated,
        BuildAgentPoolRenamed,
        BuildAgentPoolDeleted,
        BuildAgentPoolTested,
        BuildAgentPoolConnected,
        BuildAgentPoolDisconnected,
        BackupPolicyCreated,
        BackupPolicyUpdated,
        BackupPolicyRenamed,
        BackupPolicyArchived,
        BackupRunQueued,
        BackupRunStarted,
        BackupRunCompleted,
        BackupPolicyWebhookReceived,
        SwarmServiceSecurityOverridesChanged,
        SwarmServiceRuntimeFindingsChanged,
        SwarmServiceCreated,
        SwarmServiceAdopted,
        SwarmServiceUpdated,
        SwarmServiceRenamed,
        SwarmServiceDeleted,
        SwarmServiceApplied,
        SwarmServiceScaled,
        SwarmServiceForceUpdated,
        SwarmServiceOperationFailed,
        SwarmServiceDuplicated,
        SwarmServiceWebhookReceived,
        WorkflowCreated,
        WorkflowUpdated,
        WorkflowDeleted,
        WorkflowRunSucceeded,
        WorkflowRunFailed,
        WorkflowRunCancelled,
        WorkflowRunUnconfirmed,
        DashboardCreated,
        DashboardUpdated,
        DashboardSharingChanged,
        DashboardDeleted,
        InstanceHomeDashboardChanged,
        ServiceAccountCreated,
        ServiceAccountUpdated,
        ServiceAccountRenamed,
        ServiceAccountEnabled,
        ServiceAccountDisabled,
        ServiceAccountArchived,
        ServiceAccountTokenCreated,
        ServiceAccountTokenRevoked,
    }
}

impl ActivityEventType {
    #[must_use]
    pub const fn resource_type(self) -> ActivityResourceType {
        match self {
            Self::DeploymentSecurityOverridesChanged
            | Self::DeploymentRuntimeFindingsChanged
            | Self::DeploymentCreated
            | Self::DeploymentDuplicated
            | Self::DeploymentUpdated
            | Self::DeploymentRenamed
            | Self::DeploymentDeleted
            | Self::DeploymentStarted
            | Self::DeploymentStopped
            | Self::DeploymentPaused
            | Self::DeploymentApplied
            | Self::DeploymentPolicyEvaluated
            | Self::DeploymentOperationRejected
            | Self::DeploymentDegraded
            | Self::DeploymentAdopted => ActivityResourceType::Deployment,
            Self::PlatformCreated
            | Self::PlatformDeleted
            | Self::PlatformConnected
            | Self::PlatformDisconnected
            | Self::PlatformLimitExceptionChanged
            | Self::PlatformProtectionsChanged
            | Self::PlatformAvailabilityChanged
            | Self::PlatformRenamed
            | Self::PlatformNodeAgentLifecycle => ActivityResourceType::Platform,
            Self::BindingChanged => ActivityResourceType::Binding,
            Self::StackBindingChanged => ActivityResourceType::Stack,
            Self::DeploymentBindingChanged => ActivityResourceType::Deployment,
            Self::SwarmServiceBindingChanged => ActivityResourceType::SwarmService,
            Self::CredentialChanged => ActivityResourceType::Credential,
            Self::RegistryCreated
            | Self::RegistryRenamed
            | Self::RegistryUpdated
            | Self::RegistryDeleted => ActivityResourceType::Registry,
            Self::AlertRuleCreated
            | Self::AlertRuleUpdated
            | Self::AlertRuleDeleted
            | Self::AlertRuleRenamed => ActivityResourceType::AlertRule,
            Self::GitRepoCreated
            | Self::GitRepoUpdated
            | Self::GitRepoDeleted
            | Self::GitRepoRenamed
            | Self::GitRepoPulled
            | Self::GitRepoCloned
            | Self::GitRepoWebhookReceived => ActivityResourceType::GitRepository,
            Self::OidcProviderCreated
            | Self::OidcProviderUpdated
            | Self::OidcProviderRenamed
            | Self::OidcProviderDeleted => ActivityResourceType::OidcProvider,
            Self::ScriptCreated
            | Self::ScriptUpdated
            | Self::ScriptRenamed
            | Self::ScriptDeleted
            | Self::ScriptRunQueued
            | Self::ScriptRunCleanupResolved
            | Self::ScriptRunStarted
            | Self::ScriptRunSucceeded
            | Self::ScriptRunFailed
            | Self::ScriptRunTimedOut
            | Self::ScriptRunCancelled
            | Self::ScriptRunRejected
            | Self::ScriptWebhookReceived => ActivityResourceType::Script,
            Self::StackSecurityOverridesChanged
            | Self::StackRuntimeFindingsChanged
            | Self::StackCreated
            | Self::StackDuplicated
            | Self::StackUpdated
            | Self::StackRenamed
            | Self::StackDeleted
            | Self::StackStarted
            | Self::StackStopped
            | Self::StackPaused
            | Self::StackApplied
            | Self::StackRollback
            | Self::StackPolicyEvaluated
            | Self::StackOperationUnconfirmed
            | Self::StackOperationRejected
            | Self::StackDegraded
            | Self::StackDriftDetected
            | Self::StackDriftResolved
            | Self::StackReconciliationAttempted
            | Self::StackGitUpdateAvailable
            | Self::StackGitAutoUpdated
            | Self::StackGitAutoDeployFailed
            | Self::StackImported
            | Self::StackWebhookReceived => ActivityResourceType::Stack,
            Self::WorkflowCreated
            | Self::WorkflowUpdated
            | Self::WorkflowDeleted
            | Self::WorkflowRunSucceeded
            | Self::WorkflowRunFailed
            | Self::WorkflowRunCancelled
            | Self::WorkflowRunUnconfirmed => ActivityResourceType::Workflow,
            Self::DashboardCreated
            | Self::DashboardUpdated
            | Self::DashboardDeleted
            | Self::DashboardSharingChanged => ActivityResourceType::Dashboard,
            Self::InstanceHomeDashboardChanged
            | Self::InstanceConfigurationUpdated
            | Self::InstanceToolChanged
            | Self::InstanceRestarted => ActivityResourceType::Instance,
            Self::InstallationSettingsUpdated
            | Self::InitialAdministratorCreated
            | Self::UserProfileUpdated
            | Self::UserPreferencesUpdated
            | Self::UserPasswordChanged
            | Self::UserSessionRevoked
            | Self::UserOtherSessionsRevoked
            | Self::UserMfaEnabled
            | Self::UserMfaDisabled
            | Self::UserMfaVerificationFailed
            | Self::UserMfaRecoveryCodeUsed
            | Self::UserMfaRecoveryCodesRegenerated
            | Self::UserMfaResetByAdministrator
            | Self::UserCreated
            | Self::UserUpdated
            | Self::UserRenamed
            | Self::UserDeleted => ActivityResourceType::User,
            Self::TeamCreated | Self::TeamUpdated | Self::TeamRenamed | Self::TeamDeleted => {
                ActivityResourceType::Team
            }
            Self::RoleCreated | Self::RoleUpdated | Self::RoleRenamed | Self::RoleDeleted => {
                ActivityResourceType::Role
            }
            Self::UpdateDiscovered
            | Self::UpdateChecksChanged
            | Self::AgentUpdate
            | Self::UpdateScheduleFinished
            | Self::AgentUpdateScheduleChanged
            | Self::InstanceUpdateStarted
            | Self::InstanceUpdateCompleted
            | Self::InstanceUpdateFailed
            | Self::InstanceUpdatePostponed
            | Self::InstanceUpdateRecovered => ActivityResourceType::Updates,
            Self::LicenseInstalled
            | Self::LicenseReplaced
            | Self::LicenseRemoved
            | Self::LicenseEnteredGracePeriod
            | Self::LicenseExpired
            | Self::LicenseValidationFailed => ActivityResourceType::License,
            Self::VolumeContentDownloaded => ActivityResourceType::Volume,
            Self::BuildCreated
            | Self::BuildUpdated
            | Self::BuildRenamed
            | Self::BuildDeleted
            | Self::BuildRunQueued
            | Self::BuildRunStarted
            | Self::BuildRunSucceeded
            | Self::BuildRunFailed
            | Self::BuildRunTimedOut
            | Self::BuildRunCleanupResolved
            | Self::BuildRunCancelled
            | Self::BuildWebhookReceived => ActivityResourceType::Build,
            Self::BuildAgentPoolCreated
            | Self::BuildAgentPoolUpdated
            | Self::BuildAgentPoolRenamed
            | Self::BuildAgentPoolDeleted
            | Self::BuildAgentPoolConnected
            | Self::BuildAgentPoolDisconnected
            | Self::BuildAgentPoolTested => ActivityResourceType::BuildAgentPool,
            Self::BackupPolicyCreated
            | Self::BackupPolicyUpdated
            | Self::BackupPolicyRenamed
            | Self::BackupPolicyArchived
            | Self::BackupRunQueued
            | Self::BackupRunStarted
            | Self::BackupRunCompleted
            | Self::BackupPolicyWebhookReceived => ActivityResourceType::BackupPolicy,
            Self::SwarmServiceSecurityOverridesChanged
            | Self::SwarmServiceRuntimeFindingsChanged
            | Self::SwarmServiceCreated
            | Self::SwarmServiceAdopted
            | Self::SwarmServiceUpdated
            | Self::SwarmServiceRenamed
            | Self::SwarmServiceDeleted
            | Self::SwarmServiceApplied
            | Self::SwarmServiceScaled
            | Self::SwarmServiceForceUpdated
            | Self::SwarmServiceOperationFailed
            | Self::SwarmServiceDuplicated
            | Self::SwarmServiceWebhookReceived => ActivityResourceType::SwarmService,
            Self::ServiceAccountCreated
            | Self::ServiceAccountUpdated
            | Self::ServiceAccountRenamed
            | Self::ServiceAccountEnabled
            | Self::ServiceAccountDisabled
            | Self::ServiceAccountArchived
            | Self::ServiceAccountTokenCreated
            | Self::ServiceAccountTokenRevoked => ActivityResourceType::ServiceAccount,
        }
    }
}
