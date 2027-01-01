import {
  AlertRuleStatus,
  ScriptRunStatus,
  BackupRunItemStatus,
  BackupRestoreStatus,
  BackupRunStatus,
  BuildAgentPoolValidationStatus,
  BuildRunStatus,
  BackupRepositoryStatus,
  ContainerStateStatus,
  DeploymentStatus,
  GitRepositoryStatus,
  PlatformStatus,
  RegistryStatus,
  StackReleaseStatus,
} from '@/api/generated/api.types';
import type { StatusTone } from './status-tone';

/*
 * The single place that maps Citadel states to status tones. StateIndicator (dots, icons)
 * and StateBadge (badges) only render what these functions return.
 */

export type StateValue =
  | boolean
  | string
  | ContainerStateStatus
  | RegistryStatus
  | DeploymentStatus
  | StackReleaseStatus
  | PlatformStatus
  | AlertRuleStatus
  | BackupRepositoryStatus
  | BackupRunStatus
  | BuildAgentPoolValidationStatus
  | BuildRunStatus
  | BackupRunItemStatus
  | BackupRestoreStatus
  | GitRepositoryStatus
  | ScriptRunStatus;

export type StateIndicatorKind =
  | 'alertSeverity'
  | 'job'
  | 'scriptRun'
  | 'backupRun'
  | 'backupRestore'
  | 'buildAgentPoolValidation'
  | 'buildRun'
  | 'gitSync'
  | 'container'
  | 'platform'
  | 'swarmNode'
  | 'swarmTask';

export type StatusStyle = {
  tone: StatusTone;
  tooltip: string;
};

const getScriptRunStatusStyle = (value: StateValue): StatusStyle | undefined => {
  switch (value) {
    case ScriptRunStatus.Queued:
      return { tone: 'queued', tooltip: 'Queued' };
    case ScriptRunStatus.Running:
      return { tone: 'info', tooltip: 'Running' };
    case ScriptRunStatus.Succeeded:
      return { tone: 'success', tooltip: 'Succeeded' };
    case ScriptRunStatus.Failed:
    case ScriptRunStatus.TimedOut:
      return { tone: 'danger', tooltip: String(value) };
    case ScriptRunStatus.Rejected:
      return { tone: 'danger', tooltip: String(value) };
    case ScriptRunStatus.Cancelled:
      return { tone: 'neutral', tooltip: String(value) };
    default:
      return undefined;
  }
};

const getBackupRunStatusStyle = (value: StateValue): StatusStyle | undefined => {
  switch (value) {
    case BackupRunStatus.Queued:
    case BackupRunItemStatus.Pending:
      return { tone: 'queued', tooltip: 'Queued' };
    case BackupRunStatus.Preparing:
    case BackupRunStatus.Running:
    case BackupRunStatus.Processing:
    case BackupRunStatus.ApplyingRetention:
    case BackupRunItemStatus.Running:
      return { tone: 'info', tooltip: String(value) };
    case BackupRunStatus.Succeeded:
    case BackupRunItemStatus.Succeeded:
      return { tone: 'success', tooltip: 'Succeeded' };
    case BackupRunStatus.SucceededWithWarnings:
      return { tone: 'warning', tooltip: 'Succeeded with warnings' };
    case BackupRunStatus.Failed:
    case BackupRunStatus.TimedOut:
    case BackupRunStatus.Interrupted:
    case BackupRunItemStatus.Failed:
      return { tone: 'danger', tooltip: String(value) };
    case BackupRunStatus.Rejected:
      return { tone: 'danger', tooltip: String(value) };
    case BackupRunStatus.Cancelled:
    case BackupRunItemStatus.Cancelled:
      return { tone: 'neutral', tooltip: String(value) };
    default:
      return undefined;
  }
};

const getBackupRestoreStatusStyle = (value: StateValue): StatusStyle | undefined => {
  switch (value) {
    case BackupRestoreStatus.Queued:
      return { tone: 'queued', tooltip: 'Queued' };
    case BackupRestoreStatus.Preparing:
    case BackupRestoreStatus.Running:
      return { tone: 'info', tooltip: String(value) };
    case BackupRestoreStatus.Succeeded:
      return { tone: 'success', tooltip: 'Succeeded' };
    case BackupRestoreStatus.SucceededWithWarnings:
      return { tone: 'warning', tooltip: 'Succeeded with warnings' };
    case BackupRestoreStatus.Failed:
    case BackupRestoreStatus.TimedOut:
    case BackupRestoreStatus.Interrupted:
      return { tone: 'danger', tooltip: String(value) };
    case BackupRestoreStatus.Rejected:
      return { tone: 'danger', tooltip: String(value) };
    case BackupRestoreStatus.Cancelled:
      return { tone: 'neutral', tooltip: String(value) };
    default:
      return undefined;
  }
};

const getBuildRunStatusStyle = (value: StateValue): StatusStyle | undefined => {
  switch (value) {
    case BuildRunStatus.Queued:
      return { tone: 'queued', tooltip: 'Queued' };
    case BuildRunStatus.Preparing:
    case BuildRunStatus.Running:
      return { tone: 'info', tooltip: String(value) };
    case BuildRunStatus.Succeeded:
      return { tone: 'success', tooltip: 'Succeeded' };
    case BuildRunStatus.Failed:
    case BuildRunStatus.TimedOut:
    case BuildRunStatus.Interrupted:
      return { tone: 'danger', tooltip: String(value) };
    case BuildRunStatus.Cancelled:
      return { tone: 'neutral', tooltip: String(value) };
    default:
      return undefined;
  }
};

const getBuildAgentPoolValidationStatusStyle = (value: StateValue): StatusStyle | undefined => {
  switch (value) {
    case BuildAgentPoolValidationStatus.Ready:
      return { tone: 'success', tooltip: 'Ready' };
    case BuildAgentPoolValidationStatus.Invalid:
      return { tone: 'danger', tooltip: 'Invalid' };
    case BuildAgentPoolValidationStatus.Degraded:
      return { tone: 'warning', tooltip: 'Degraded' };
    case BuildAgentPoolValidationStatus.NotTested:
      return { tone: 'unknown', tooltip: 'Not tested' };
    default:
      return undefined;
  }
};

const getContainerStatusStyle = (value: StateValue): StatusStyle | undefined => {
  // Docker inspection uses lowercase states; inventory uses the API enum names.
  switch (String(value).toLowerCase()) {
    case 'unknown':
      return { tone: 'unknown', tooltip: 'Unknown' };
    case 'created':
      return { tone: 'idle', tooltip: 'Created' };
    case 'running':
      return { tone: 'success', tooltip: 'Running' };
    case 'paused':
      return { tone: 'warning', tooltip: 'Paused' };
    case 'restarting':
      return { tone: 'queued', tooltip: 'Restarting' };
    case 'removing':
      return { tone: 'queued', tooltip: 'Removing' };
    case 'exited':
      return { tone: 'neutral', tooltip: 'Exited' };
    case 'dead':
      return { tone: 'danger', tooltip: 'Dead' };
    case 'offline':
      return { tone: 'danger', tooltip: 'Offline' };
    default:
      return undefined;
  }
};

const getPlatformStatusStyle = (value: StateValue): StatusStyle | undefined => {
  switch (value) {
    case PlatformStatus.Online:
      return { tone: 'success', tooltip: 'Online' };
    case PlatformStatus.Disabled:
      return { tone: 'unknown', tooltip: 'Disabled' };
    case PlatformStatus.Maintenance:
      return { tone: 'info', tooltip: 'Maintenance' };
    case PlatformStatus.Offline:
      return { tone: 'danger', tooltip: 'Offline' };
    default:
      return { tone: 'unknown', tooltip: 'Unknown' };
  }
};

const getSwarmTaskStatusStyle = (value: StateValue): StatusStyle => {
  switch (String(value).toLowerCase()) {
    case 'running':
      return { tone: 'success', tooltip: 'Running' };
    case 'failed':
    case 'rejected':
    case 'orphaned':
      return { tone: 'danger', tooltip: String(value) };
    case 'new':
    case 'pending':
    case 'assigned':
    case 'accepted':
    case 'preparing':
    case 'ready':
    case 'starting':
      return { tone: 'queued', tooltip: String(value) };
    case 'complete':
    case 'shutdown':
    case 'remove':
      return { tone: 'neutral', tooltip: String(value) };
    default:
      return { tone: 'unknown', tooltip: String(value || 'Unknown') };
  }
};

const getSwarmNodeStatusStyle = (value: StateValue): StatusStyle => {
  switch (String(value).toLowerCase()) {
    case 'ready:active':
    case 'ready':
      return { tone: 'success', tooltip: 'Ready · Active' };
    case 'ready:pause':
      return { tone: 'warning', tooltip: 'Ready · Scheduling paused' };
    case 'ready:drain':
      return { tone: 'neutral', tooltip: 'Ready · Drained' };
    case 'down':
    case 'disconnected':
      return { tone: 'danger', tooltip: String(value) };
    case 'unknown':
      return { tone: 'unknown', tooltip: 'Unknown' };
    default:
      return { tone: 'warning', tooltip: String(value || 'Unknown') };
  }
};

export const getSwarmNodeIndicatorValue = ({
  status,
  availability,
  isStale,
}: {
  status: string;
  availability: string;
  isStale: boolean;
}) => {
  if (isStale) return 'unknown';
  const normalizedStatus = status.toLowerCase();
  if (normalizedStatus === 'down' || normalizedStatus === 'disconnected') return normalizedStatus;
  return normalizedStatus === 'ready' ? `ready:${availability.toLowerCase()}` : normalizedStatus;
};

/** Tone and label for a dot, icon or indicator-driven badge. */
export const resolveStatus = (value: StateValue, enableLabel?: boolean, kind?: StateIndicatorKind): StatusStyle => {
  if (kind === 'alertSeverity') {
    return {
      tone:
        ({ critical: 'danger', warning: 'warning' } as Record<string, StatusTone>)[
          normalizeStatusValue(value as StateBadgeValue)
        ] ?? 'info',
      tooltip: String(value),
    };
  }
  if (kind === 'job') {
    const state = String(value);
    return {
      tone:
        (
          {
            failed: 'danger',
            backingoff: 'warning',
            running: 'info',
            unavailable: 'unknown',
            notstarted: 'idle',
          } as Record<string, StatusTone>
        )[normalizeStatusValue(state)] ?? 'neutral',
      tooltip: state
        .replace(/([a-z])([A-Z])/g, '$1 $2')
        .toLowerCase()
        .replace(/^./, (c) => c.toUpperCase()),
    };
  }
  // Boolean-based statuses
  if (typeof value === 'boolean') {
    return {
      tone: value ? 'success' : 'neutral',
      tooltip: value ? (enableLabel ? 'Enabled' : 'In use') : enableLabel ? 'Disabled' : 'Unused',
    };
  }

  if (kind === 'scriptRun') {
    return getScriptRunStatusStyle(value) ?? { tone: 'unknown', tooltip: String(value) };
  }

  if (kind === 'backupRun') {
    return getBackupRunStatusStyle(value) ?? { tone: 'unknown', tooltip: String(value) };
  }

  if (kind === 'backupRestore') {
    return getBackupRestoreStatusStyle(value) ?? { tone: 'unknown', tooltip: String(value) };
  }

  if (kind === 'buildRun') {
    return getBuildRunStatusStyle(value) ?? { tone: 'unknown', tooltip: String(value) };
  }

  if (kind === 'gitSync') {
    switch (value) {
      case 'Healthy':
        return { tone: 'success', tooltip: 'Last sync succeeded' };
      case 'Degraded':
        return { tone: 'danger', tooltip: 'Last sync failed' };
      case 'Syncing':
        return { tone: 'info', tooltip: 'Syncing' };
      case 'Pending':
        return { tone: 'queued', tooltip: 'Sync queued' };
      default:
        return { tone: 'unknown', tooltip: 'Sync status unknown' };
    }
  }

  if (kind === 'buildAgentPoolValidation') {
    return getBuildAgentPoolValidationStatusStyle(value) ?? { tone: 'unknown', tooltip: String(value) };
  }

  if (kind === 'container') {
    return getContainerStatusStyle(value) ?? { tone: 'unknown', tooltip: String(value) };
  }

  if (kind === 'platform') {
    return getPlatformStatusStyle(value) ?? { tone: 'unknown', tooltip: String(value) };
  }

  if (kind === 'swarmTask') {
    return getSwarmTaskStatusStyle(value);
  }

  if (kind === 'swarmNode') {
    return getSwarmNodeStatusStyle(value);
  }

  // Enum-based statuses
  switch (value) {
    // Registries
    case RegistryStatus.Active:
      return { tone: 'success', tooltip: 'Active' };
    case RegistryStatus.Disabled:
      return { tone: 'neutral', tooltip: 'Disabled' };
    case RegistryStatus.Deprecated:
      return { tone: 'warning', tooltip: 'Deprecated' };
    // Deployment/Stack
    case DeploymentStatus.Unknown:
    case StackReleaseStatus.Unknown:
      return { tone: 'unknown', tooltip: 'Unknown' };
    case DeploymentStatus.Created:
    case StackReleaseStatus.Created:
      return { tone: 'idle', tooltip: 'Created' };
    case DeploymentStatus.Healthy:
    case StackReleaseStatus.Healthy:
      return { tone: 'success', tooltip: 'Healthy' };
    case StackReleaseStatus.TimedOut:
      return { tone: 'danger', tooltip: 'Timed out' };
    case DeploymentStatus.Failed:
    case StackReleaseStatus.Failed:
      return { tone: 'danger', tooltip: 'Failed' };
    case DeploymentStatus.Stopped:
    case StackReleaseStatus.Stopped:
      return { tone: 'neutral', tooltip: 'Stopped' };
    case DeploymentStatus.Degraded:
    case StackReleaseStatus.Degraded:
      return { tone: 'warning', tooltip: 'Degraded' };
    case StackReleaseStatus.Paused:
      return { tone: 'warning', tooltip: 'Paused' };
    case DeploymentStatus.Applying:
    case DeploymentStatus.Pending:
    case StackReleaseStatus.Applying:
    case StackReleaseStatus.Pending:
      return { tone: 'queued', tooltip: 'Pending' };
    // Alerters
    case AlertRuleStatus.Enabled:
      return { tone: 'success', tooltip: 'Enabled' };
    case AlertRuleStatus.Disabled:
      return { tone: 'neutral', tooltip: 'Disabled' };
    // Backup repositories
    case BackupRepositoryStatus.Unavailable:
      return { tone: 'danger', tooltip: 'Unavailable' };
    case BackupRepositoryStatus.Ready:
      return { tone: 'success', tooltip: 'Ready' };
    case BackupRepositoryStatus.Uninitialized:
      return { tone: 'idle', tooltip: 'Uninitialized' };
    case BackupRepositoryStatus.Unknown:
      return { tone: 'unknown', tooltip: 'Unknown' };
    // Script runs
    case ScriptRunStatus.Queued:
    case ScriptRunStatus.Running:
    case ScriptRunStatus.Succeeded:
    case ScriptRunStatus.Failed:
    case ScriptRunStatus.TimedOut:
    case ScriptRunStatus.Cancelled:
    case ScriptRunStatus.Rejected:
      return getScriptRunStatusStyle(value) ?? { tone: 'unknown', tooltip: String(value) };
    case BuildRunStatus.Queued:
    case BuildRunStatus.Preparing:
    case BuildRunStatus.Running:
    case BuildRunStatus.Succeeded:
    case BuildRunStatus.Failed:
    case BuildRunStatus.TimedOut:
    case BuildRunStatus.Cancelled:
    case BuildRunStatus.Interrupted:
      return getBuildRunStatusStyle(value) ?? { tone: 'unknown', tooltip: String(value) };
    // Git Repos
    case GitRepositoryStatus.Unknown:
      return { tone: 'unknown', tooltip: 'Unknown' };
    // Containers
    case ContainerStateStatus.Created:
    case ContainerStateStatus.Exited:
    case ContainerStateStatus.Paused:
    case ContainerStateStatus.Running:
    case ContainerStateStatus.Offline:
      return getContainerStatusStyle(value) ?? { tone: 'unknown', tooltip: String(value) };
    default:
      return { tone: 'unknown', tooltip: String(value) };
  }
};

export type StateBadgeKind =
  | 'activity'
  | 'alertEvent'
  | 'alertSeverity'
  | 'default'
  | 'container'
  | 'health'
  | 'license'
  | 'job'
  | 'run'
  | 'operation'
  | 'security'
  | 'swarmNode'
  | 'swarmTask'
  | 'tool'
  | 'visibility';

export const normalizeStatusValue = (value: StateBadgeValue) =>
  String(value ?? '')
    .toLowerCase()
    .replace(/[\s_-]/g, '');

export const isFailedRunStatus = (value?: string) =>
  ['failed', 'timedout', 'interrupted', 'rejected'].includes(normalizeStatusValue(value));

const getRunStyle = (value: string): StatusTone => {
  if (value === 'succeeded') return 'success';
  if (value === 'succeededwithwarnings') return 'warning';
  if (value === 'unconfirmed') return 'warning';
  if (value === 'skipped') return 'neutral';
  if (value === 'queued' || value === 'pending' || value === 'waiting') return 'queued';
  if (isFailedRunStatus(value)) return 'danger';
  if (value === 'cancelled' || value === 'canceled') return 'neutral';
  if (['preparing', 'running', 'applyingretention', 'restoring', 'cancelling', 'cleaning'].includes(value))
    return 'info';
  return 'unknown';
};

const getActivityStyle = (value: string): StatusTone => {
  if (value === 'success') return 'success';
  if (value === 'information') return 'info';
  if (value === 'warning') return 'warning';
  if (value === 'failure') return 'danger';
  return 'unknown';
};

const getAlertEventStyle = (value: string): StatusTone => {
  if (value === 'active') return 'danger';
  if (value === 'acknowledged') return 'warning';
  if (value === 'resolved') return 'success';
  return 'unknown';
};

const getDefaultStyle = (value: string): StatusTone => {
  if (['success', 'succeeded', 'healthy', 'ready', 'online', 'active', 'enabled', 'valid'].includes(value)) {
    return 'success';
  }
  if (
    [
      'failed',
      'failure',
      'error',
      'rejected',
      'timedout',
      'interrupted',
      'offline',
      'dead',
      'invalid',
      'unavailable',
    ].includes(value)
  ) {
    return 'danger';
  }
  if (['warning', 'degraded', 'paused', 'deprecated'].includes(value)) return 'warning';
  if (['queued', 'pending', 'applying', 'restarting', 'removing'].includes(value)) return 'queued';
  if (['created', 'uninitialized', 'notstarted'].includes(value)) return 'idle';
  if (value === 'unknown') return 'unknown';
  if (['cancelled', 'canceled', 'disabled', 'stopped', 'exited', 'unused', 'nottested'].includes(value))
    return 'neutral';
  return 'info';
};

/** Tone for a badge; kinds shared with dots resolve through resolveStatus so both always agree. */
export const resolveBadgeTone = (value: StateBadgeValue, kind: StateBadgeKind): StatusTone => {
  if (value === null || value === undefined || value === '') return 'unknown';
  if (kind === 'default' && typeof value === 'boolean') return value ? 'success' : 'neutral';
  const normalized = normalizeStatusValue(value);
  if (kind === 'license') {
    if (normalized === 'community') return 'neutral';
    if (normalized === 'valid') return 'success';
    if (normalized === 'graceperiod' || normalized === 'notyetvalid') return 'warning';
    return 'danger';
  }
  if (kind === 'security') {
    if (normalized === 'review') return 'warning';
    if (normalized === 'unknown') return 'unknown';
    if (normalized === 'tls') return 'success';
    if (normalized === 'https' || normalized === 'required') return 'info';
    return 'neutral';
  }
  if (kind === 'tool') {
    if (normalized === 'installed') return 'success';
    if (normalized === 'notinstalled') return 'neutral';
    if (normalized === 'updateavailable') return 'info';
    if (normalized === 'damaged' || normalized === 'unavailable') return 'danger';
    return 'unknown';
  }
  if (kind === 'visibility') {
    if (normalized === 'instanceshared') return 'info';
    if (normalized === 'restricted') return 'special';
    return 'neutral';
  }
  if (
    kind === 'job' ||
    kind === 'container' ||
    kind === 'swarmTask' ||
    kind === 'swarmNode' ||
    kind === 'alertSeverity'
  )
    return resolveStatus(String(value), false, kind).tone;
  if (kind === 'health') {
    if (normalized === 'healthy') return 'success';
    if (normalized === 'starting') return 'queued';
    if (normalized === 'unhealthy') return 'danger';
    return normalized === 'unknown' ? 'unknown' : 'neutral';
  }
  if (kind === 'activity') return getActivityStyle(normalized);
  if (kind === 'alertEvent') return getAlertEventStyle(normalized);
  if (kind === 'operation') {
    if (['starting', 'checking', 'review'].includes(normalized)) return 'queued';
    if (normalized === 'cleaned') return 'success';
    if (normalized === 'processing' || normalized === 'accepted') return 'info';
    return getRunStyle(normalized);
  }
  if (kind === 'run') return getRunStyle(normalized);
  return getDefaultStyle(normalized);
};

export type StateBadgeValue = string | number | boolean | null | undefined;
