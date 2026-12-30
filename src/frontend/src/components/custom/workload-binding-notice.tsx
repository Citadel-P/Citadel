import { PlatformStatus, ResourceControlState } from '@/api/generated/api.types';
import { AlertMessage } from './alert-message';

type Workload = {
  bindingStatus?: string | null;
  needsSopsCredential?: boolean;
  controlState: ResourceControlState;
  platformStatus: PlatformStatus;
};

export function WorkloadBindingNotice({
  resource,
  action = 'Redeploy',
}: {
  resource: Workload;
  action?: 'Redeploy' | 'Apply';
}) {
  if (!resource.bindingStatus || resource.controlState === ResourceControlState.Processing) return null;
  if (resource.bindingStatus === 'Missing') {
    return (
      <AlertMessage type="warning" title="Review bindings">
        A referenced variable or secret is unavailable or its source changed. Check Bindings and any linked files before
        deploying.
      </AlertMessage>
    );
  }
  if (resource.needsSopsCredential) return null;
  return (
    <AlertMessage type="info" title="Redeployment required">
      Referenced variables or secrets have changed since the last deployment.{' '}
      {resource.platformStatus === PlatformStatus.Offline
        ? 'Wait for the platform to reconnect before applying the new values.'
        : `${action} to use the new values and any saved configuration changes.`}
    </AlertMessage>
  );
}
