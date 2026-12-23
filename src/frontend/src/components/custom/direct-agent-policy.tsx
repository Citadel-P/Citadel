import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { KeyRound, RefreshCw, ShieldOff, Signature } from 'lucide-react';
import type { DirectAgentStatusView } from '@/api/generated/api.types';
import { resourceQueryKey } from '@/api/dispatch';
import { Button } from '@/components/ui/button';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useMutate } from '@/lib/hooks';
import { Input } from '@/components/ui/input';
import { ActionWithDialog } from './action-with-dialog';
import { hybridSignatureAlgorithms, useAgentStatusInterrupted } from './agent-authentication';

export function DirectAgentPolicy({
  agentId,
  status,
  buildPool = false,
  refreshing = false,
  disabled,
}: {
  agentId: string;
  status: DirectAgentStatusView;
  buildPool?: boolean;
  refreshing?: boolean;
  disabled?: boolean;
}) {
  const [key, setKey] = useState('');
  const interrupted = useAgentStatusInterrupted();
  const client = useQueryClient();
  const format = useProfileDateTimeFormatter();
  const queryKey = buildPool
    ? resourceQueryKey('getBuildAgentPoolAgentSetup', { id: agentId })
    : resourceQueryKey('getAgentSetup', { query: { agentId } });
  const refresh = () => client.invalidateQueries({ queryKey });
  // A v3 public key is the concatenation of the 32 and 1,312 byte keys.
  const complete = /^[A-Za-z0-9+/]{1792}$/.test(key.trim());
  const mutation = useMutate('setDirectAgentPolicy');
  const readOnly = disabled || mutation.isPending;
  const apply = async (policy: 'Bound' | 'Revoked' | 'Signed') => {
    try {
      const updated = await mutation.mutateAsync({
        data: {
          agentId,
          buildPool,
          revision: status.revision,
          policy,
          publicKey: policy === 'Bound' ? key.trim() : undefined,
        },
      });
      client.setQueryData(queryKey, updated);
      setKey('');
    } finally {
      await refresh();
    }
  };
  return (
    <div className="mb-3 grid gap-2 text-sm">
      <div className="flex items-center gap-1">
        <p className="font-medium">Direct authentication · {status.policy}</p>
        <Button
          type="button"
          size="icon-xs"
          variant="ghost"
          aria-label="Refresh Direct status"
          disabled={mutation.isPending}
          onClick={() => void refresh()}>
          <RefreshCw className="size-3.5" />
        </Button>
      </div>
      {status.policy !== 'Revoked' && (
        <p className="text-xs text-muted-foreground">Hybrid authentication (PQC) · {hybridSignatureAlgorithms}</p>
      )}
      {status.fingerprint && (
        <p className="break-all font-mono text-xs text-muted-foreground">SHA-256 {status.fingerprint}</p>
      )}
      {status.policy === 'Bound' && !interrupted && !refreshing && (
        <p className="text-xs text-muted-foreground">
          {status.active ? `Verified TLS 1.3 · ${status.negotiatedGroup}` : 'No active session'}
          {status.authenticatedAt ? ` · ${format(new Date(status.authenticatedAt * 1000).toISOString(), 'exact')}` : ''}
          {` · ${status.proofs} successful handshakes · ${status.failures} failed`}
        </p>
      )}
      {status.managedByFile ? (
        <p>Managed by the Core enrollment file.</p>
      ) : (
        <details>
          <summary className="cursor-pointer">Manage Direct identity</summary>
          <div className="mt-2 grid gap-2">
            <p className="text-xs text-muted-foreground">
              For a bound session, run <code>citadel-agent direct-init-key /path/to/agent-identity/direct.key</code> on
              the Agent host in an existing private directory. Paste only the public output. Use the updated command
              below with HTTPS and the same identity directory.
            </p>
            <Input
              aria-label="Agent public key"
              placeholder="Base64 Agent public key"
              value={key}
              aria-invalid={Boolean(key.trim()) && !complete}
              disabled={readOnly}
              onChange={(event) => setKey(event.target.value)}
            />
            {key.trim() && !complete && (
              <p className="text-xs text-destructive">Paste the complete public key printed by the Agent.</p>
            )}
            <div className="flex flex-wrap gap-2">
              <ActionWithDialog
                name="enroll"
                title={status.policy === 'Bound' ? 'Replace identity' : 'Enroll identity'}
                icon={<KeyRound />}
                variant="outline"
                disabled={readOnly || !complete}
                onClick={() => apply('Bound')}
                additional={
                  <p>
                    Verify this key came from the intended Agent. Applying it immediately disconnects the previous
                    identity and requires a bound TLS session.
                  </p>
                }
              />
              {status.policy !== 'Revoked' && (
                <ActionWithDialog
                  name="revoke"
                  title="Revoke access"
                  icon={<ShieldOff />}
                  variant="destructive"
                  disabled={readOnly}
                  onClick={() => apply('Revoked')}
                  additional={<p>This immediately blocks Direct calls and interrupts active streams.</p>}
                />
              )}
              {status.policy !== 'Signed' && (
                <ActionWithDialog
                  name="restore"
                  title="Use signed requests"
                  icon={<Signature />}
                  variant="outline"
                  disabled={readOnly}
                  onClick={() => apply('Signed')}
                  additional={
                    <p>
                      This enables Direct access without a pinned Agent identity. Reconfigure the Agent for signed
                      requests.
                    </p>
                  }
                />
              )}
            </div>
          </div>
        </details>
      )}
    </div>
  );
}
