import { ActivityStatus, PlatformPolicyMode, type LatestActivityView } from '@/api/generated/api.types';
import { ActivityAlertZone } from '@/components/custom/task-sheet';
import { useWorkloadProtections } from '@/features/platforms/forms/platform-security';

type Props = {
  activity: LatestActivityView;
  kind: 'Stack' | 'Deployment';
  resource: { id: string; platformId?: string | null };
};

function operationAlert(activity: LatestActivityView, info = activity.info) {
  return (
    <ActivityAlertZone
      activity={activity}
      info={info}
      date={activity.createdAt}
      title={activity.status === ActivityStatus.Failure ? 'Last operation failed' : 'Last operation warning'}
    />
  );
}

// Only the workload header reflects the current policy. Activities retain the
// evidence recorded when the operation ran.
export function WorkloadActivityAlert(props: Props) {
  const { activity, resource } = props;
  const { info, status } = activity;
  const hasStackFindings =
    (info.$type === 'StackApplied' || info.$type === 'StackRollback') && info.result.warnings?.length;
  const policyWarning =
    status === ActivityStatus.Warning &&
    (info.$type === 'DeploymentApplied' ||
      info.$type === 'DeploymentPolicyEvaluated' ||
      info.$type === 'StackPolicyEvaluated' ||
      info.$type === 'DeploymentRuntimeFindingsChanged' ||
      info.$type === 'StackRuntimeFindingsChanged');

  if (!resource.platformId || !resource.id || (!hasStackFindings && !policyWarning)) return operationAlert(activity);
  return <PolicyActivityAlert {...props} />;
}

function PolicyActivityAlert({ activity, kind, resource }: Props) {
  const { policy, isLoading } = useWorkloadProtections(resource.platformId, kind, resource.id);
  if (!isLoading && policy?.mode !== PlatformPolicyMode.Disabled) return operationAlert(activity);

  const { info, status } = activity;
  if (status === ActivityStatus.Failure && (info.$type === 'StackApplied' || info.$type === 'StackRollback')) {
    return operationAlert(activity, { ...info, result: { ...info.result, warnings: [] } });
  }
  return null;
}
