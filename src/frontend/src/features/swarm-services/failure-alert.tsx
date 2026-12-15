import {
  type ManagedSwarmServiceView,
  SwarmServiceHealth,
  SwarmServiceOperationState,
  SwarmServiceSynchronizationState,
} from '@/api/generated/api.types';
import { AlertMessage } from '@/components/custom/alert-message';

export function serviceReviewState(service: ManagedSwarmServiceView) {
  const operation = service.currentOperation?.state;
  if (
    operation === SwarmServiceOperationState.OwnershipConflict ||
    service.synchronizationState === SwarmServiceSynchronizationState.OwnershipConflict
  ) {
    return SwarmServiceOperationState.OwnershipConflict;
  }
  if (
    operation === SwarmServiceOperationState.OutcomeUnknown ||
    service.synchronizationState === SwarmServiceSynchronizationState.OutcomeUnknown
  ) {
    return SwarmServiceOperationState.OutcomeUnknown;
  }
}

export const SwarmServiceFailureAlert = ({
  resource,
  expanded,
}: {
  resource: ManagedSwarmServiceView;
  expanded?: boolean;
}) => {
  const operationState = resource.currentOperation?.state;
  const review = serviceReviewState(resource);
  const operationFailed =
    operationState === SwarmServiceOperationState.Canceled ||
    operationState === SwarmServiceOperationState.Rejected ||
    operationState === SwarmServiceOperationState.NotAccepted;
  if (resource.health !== SwarmServiceHealth.Failed && !operationFailed && !review) return null;

  const healthy =
    resource.health === SwarmServiceHealth.Healthy &&
    resource.synchronizationState !== SwarmServiceSynchronizationState.OwnershipConflict;
  const result = resource.currentOperation?.resultMessage?.trim();
  let title: string;
  let message: string;
  if (review) {
    title =
      review === SwarmServiceOperationState.OwnershipConflict
        ? 'Service ownership conflict'
        : 'Service operation outcome unknown';
    message =
      (operationState === review && result) ||
      'Check the Service in Docker Swarm and review Activities before retrying.';
  } else {
    title = !healthy
      ? 'Service operation failed'
      : operationState === SwarmServiceOperationState.Canceled
        ? 'Previous service operation canceled'
        : 'Previous service operation failed';
    message =
      (operationFailed && result) ||
      (!operationFailed && resource.updateMessage?.trim()) ||
      (healthy || !resource.dockerServiceId
        ? 'Review the last operation in Activities for details.'
        : 'Docker could not complete the Service rollout. Check the Runtime tasks for details.');
  }

  return (
    <AlertMessage type={healthy ? 'warning' : 'error'} title={title} defaultExpanded={expanded}>
      {healthy && <span>The service is currently healthy. </span>}
      <span>{message}</span>
    </AlertMessage>
  );
};
