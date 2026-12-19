import { requestErrorStatus } from '@/lib/request-error';
import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import type { ExternalSecretInput, SecretDefinitionView } from '@/api/generated/api.types';
import { useMutate, useRead } from '@/lib/hooks';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogTitle, DialogDescription, DialogHeader } from '@/components/ui/dialog';
import { useCredentialsGroup } from '@/features/credentials/useCredentialsGroup';
import { savedSecretLabel, toExternalSecretInput, normalizeExternalSecretInput } from '@/lib/resource-binding-input';
import { EditExternalSecretDialog } from './secret-fields';
import { invalidateBindingQueries } from './actions';

export function SavedSecrets({ close, onPick }: { close: () => void; onPick: (secret: SecretDefinitionView) => void }) {
  const { data, error, isLoading } = useRead('listSecretDefinitions', { query: { includeUnassigned: true } });
  const secrets = data?.data.secrets ?? [];
  const canManage = !!data?.data.capabilities.canWrite && !error;
  const { credentials } = useCredentialsGroup([], true);
  const providers = (credentials ?? []).filter((c) => c.canUse && c.usage === 'SecretProvider');
  const update = useMutate('updateExternalSecret');
  const remove = useMutate('deleteSecretDefinition');
  const [editing, setEditing] = useState<SecretDefinitionView>();
  const [input, setInput] = useState<ExternalSecretInput>();
  const client = useQueryClient();
  return (
    <Dialog open onOpenChange={(v) => !v && close()}>
      <DialogContent className="max-h-[85dvh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>Manage saved secrets</DialogTitle>
          <DialogDescription>
            Global secrets can be reused by authorized workloads. Unassigned secrets can only be deleted.
          </DialogDescription>
        </DialogHeader>
        {isLoading ? (
          <p>Loading secrets…</p>
        ) : !canManage ? (
          <p role="alert">Could not load saved secrets.</p>
        ) : (
          secrets.length === 0 && <p className="text-sm text-muted-foreground">No saved secrets.</p>
        )}
        {canManage &&
          secrets.map((s) => (
            <div key={s.id} className="flex items-center gap-2 border-b pb-2 text-sm">
              <div className="min-w-0 flex-1 break-all">{savedSecretLabel(s, 'Unassigned')}</div>
              {s.global && (
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    onPick(s);
                    close();
                  }}>
                  Use
                </Button>
              )}
              {s.global && s.credentialId && (
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    update.reset();
                    setEditing(s);
                    setInput(toExternalSecretInput(s));
                  }}>
                  Edit
                </Button>
              )}
              <Button
                size="sm"
                variant="outline"
                disabled={remove.isPending}
                onClick={async () => {
                  if (!window.confirm('Delete the saved secret ' + s.name + '?')) return;
                  try {
                    await remove.mutateAsync({ id: s.id });
                    void invalidateBindingQueries(client);
                  } catch {
                    toast.error('Could not delete the secret. Check for remaining uses.');
                  }
                }}>
                Delete
              </Button>
            </div>
          ))}
        {canManage && input && editing && (
          <EditExternalSecretDialog
            open
            input={input}
            providers={providers}
            isPending={update.isPending}
            stale={
              requestErrorStatus(update.error) === 409 ||
              !secrets.some((s) => s.id === editing.id && s.revision === editing.revision && !!s.credentialId)
            }
            onOpenChange={() => setInput(undefined)}
            onInputChange={(next) => setInput(typeof next === 'function' ? next(input) : next)}
            onSave={async () => {
              if (!window.confirm('Change this reference for every consumer, including workloads you cannot see?'))
                return;
              try {
                await update.mutateAsync({
                  id: editing.id,
                  data: { ...normalizeExternalSecretInput(input), expected: editing.updatedAt, confirmImpact: true },
                });
                setInput(undefined);
                void invalidateBindingQueries(client);
              } catch (error) {
                if (requestErrorStatus(error) === 409 || requestErrorStatus(error) === 404) {
                  void invalidateBindingQueries(client);
                  return;
                }
                toast.error('Could not save this reference.');
              }
            }}
          />
        )}
      </DialogContent>
    </Dialog>
  );
}
