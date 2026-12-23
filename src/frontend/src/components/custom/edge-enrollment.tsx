import type { EdgeEnrollmentView, EdgeStatusView } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { KeyRound, Loader2 } from 'lucide-react';
import { edgeSignatureAlgorithms, useAgentStatusInterrupted } from './agent-authentication';

export function EdgeEnrollment({
  edgeStatus,
  enrollment,
  isEdgeStatusLoading,
  isPending,
  disabled,
  onRegenerate,
  target,
}: {
  edgeStatus?: EdgeStatusView;
  enrollment?: EdgeEnrollmentView;
  isEdgeStatusLoading?: boolean;
  isPending?: boolean;
  disabled?: boolean;
  onRegenerate?: () => void;
  target: 'platform' | 'build pool';
}) {
  const interrupted = useAgentStatusInterrupted();
  const status = interrupted && edgeStatus?.connectionStatus === 'Connected' ? undefined : edgeStatus?.connectionStatus;
  const algorithms = edgeSignatureAlgorithms(edgeStatus?.protocolVersion);
  const pending = status === 'PendingEnrollment';
  const recovering = pending && Boolean(edgeStatus?.agentFingerprint);
  const expiry = enrollment?.expiresAtUtc ?? edgeStatus?.enrollmentExpiresAtUtc;
  const label = recovering
    ? 'Replace Enrollment Token'
    : enrollment
      ? 'Generate New Token'
      : 'Generate Enrollment Token';

  return (
    <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div className="flex items-start gap-3">
        <KeyRound className="mt-0.5 size-4 shrink-0 text-primary" />
        <div className="grid gap-1 text-sm">
          <div className="font-medium">
            {pending
              ? 'Pending enrollment'
              : (status ?? (isEdgeStatusLoading ? 'Loading status...' : 'Status unavailable'))}
          </div>
          <div className="text-xs text-muted-foreground">
            {recovering ? (
              <p>
                Restart the Agent with its original data volume. If it never saved its ID and the token expired, replace
                the token on the same Docker host. This invalidates the previous token.
              </p>
            ) : pending ? (
              <p>Generate a one-time token and run the Docker command on the target host.</p>
            ) : status === 'Revoked' ? (
              <p>Create a new {target} to enroll a fresh Agent.</p>
            ) : status === 'Connected' ? (
              algorithms && (
                <p>
                  Last connection · Protocol v{edgeStatus?.protocolVersion} · Hybrid authentication (PQC) · {algorithms}
                </p>
              )
            ) : status ? (
              <p>Reconnect using the Agent’s saved identity and key.</p>
            ) : null}
            {pending && expiry && <p>Token expires {new Date(expiry).toLocaleString()}. It is shown once.</p>}
          </div>
        </div>
      </div>
      {pending && (
        <Button
          type="button"
          className="w-fit"
          variant={enrollment ? 'outline' : 'default'}
          disabled={disabled || isPending || isEdgeStatusLoading || !onRegenerate}
          onClick={onRegenerate}>
          {isPending && <Loader2 className="size-4 animate-spin" />}
          {label}
        </Button>
      )}
    </div>
  );
}
