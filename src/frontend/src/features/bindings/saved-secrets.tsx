import { CitadelIcons } from '@/lib/icons';
import { requestErrorMessage, requestErrorStatus } from '@/lib/request-error';
import { useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { toast } from 'sonner';
import type { SecretDefinitionView } from '@/api/generated/api.types';
import { useMutate } from '@/lib/hooks';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogDescription,
  DialogHeader,
  DialogFooter,
} from '@/components/ui/dialog';
import { useCredentialsGroup } from '@/features/credentials/useCredentialsGroup';
import { toExternalSecretInput, normalizeExternalSecretInput } from '@/lib/resource-binding-input';
import { EditExternalSecretDialog } from './secret-fields';
import { invalidateBindingQueries } from './actions';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import type { ActionData } from '@/pages/types';
import { DropdownActionButton } from '@/components/custom/dropdown-with-dialog';
import { KeyRound, Link2, Plus, Trash2 } from 'lucide-react';

export function SecretActions({
  secret,
  standalone,
  onUse,
  onEdit,
  onConfirm,
}: {
  onConfirm: (action: ActionData) => void;
  secret: SecretDefinitionView;
  standalone: boolean;
  onUse: () => void;
  onEdit: () => void;
}) {
  const remove = useMutate('deleteSecretDefinition');
  const client = useQueryClient();
  const internal = secret.providerType === 'InternalEncrypted';
  return (
    <>
      {secret.global && <DropdownActionButton title="Use in binding" icon={<Plus />} onClick={onUse} />}
      {secret.global && (internal || secret.credentialId) && (
        <DropdownActionButton
          title={internal ? 'Replace value' : 'Edit reference'}
          icon={internal ? <KeyRound /> : <Link2 />}
          onClick={onEdit}
        />
      )}
      {standalone && (
        <DropdownActionButton
          title="Delete secret"
          icon={<Trash2 />}
          variant="destructive"
          disabled={remove.isPending}
          onClick={() =>
            onConfirm({
              title: 'Delete secret',
              name: secret.name,
              icon: <Trash2 />,
              variant: 'destructive',
              description:
                'Permanently delete this saved secret. Citadel checks for remaining references before deleting it.',
              onClick: async () => {
                await remove.mutateAsync({ id: secret.id });
                void invalidateBindingQueries(client);
              },
            })
          }
        />
      )}
    </>
  );
}

type EditProps = {
  secret: SecretDefinitionView;
  stale: boolean;
  close: () => void;
};

export function EditSharedSecret({ secret, stale, close }: EditProps) {
  const client = useQueryClient();
  const [conflict, setConflict] = useState(false);
  const [pending, setPending] = useState(false);
  const replace = useMutate('replaceInternalSecret');
  const update = useMutate('updateExternalSecret');
  const value = useRef<HTMLInputElement>(null);
  const blocked = stale || conflict;
  async function save(change: () => Promise<unknown>) {
    if (pending || blocked) return;
    setPending(true);
    try {
      await change();
      void invalidateBindingQueries(client);
      close();
    } catch (error) {
      if ([404, 409].includes(requestErrorStatus(error) ?? 0)) {
        setConflict(true);
        void invalidateBindingQueries(client);
      } else {
        if (secret.providerType !== 'InternalEncrypted') toast.error(requestErrorMessage(error));
      }
    } finally {
      setPending(false);
    }
  }

  if (secret.providerType !== 'InternalEncrypted') {
    return (
      <EditReference
        secret={secret}
        stale={blocked}
        close={close}
        pending={pending}
        onSave={(input) => {
          return save(() =>
            update.mutateAsync({
              id: secret.id,
              data: { ...normalizeExternalSecretInput(input), expected: secret.revision, confirmImpact: true },
            }),
          );
        }}
      />
    );
  }

  return (
    <Dialog open onOpenChange={(open) => !open && !pending && close()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle icon={CitadelIcons.Secret}>Replace value</DialogTitle>
          <DialogDescription>
            This replaces {secret.name} for every consumer, including resources you cannot see. Running workloads pick
            up the new value on their next deployment.
          </DialogDescription>
        </DialogHeader>
        {blocked && (
          <p role="alert" className="text-sm text-destructive">
            This saved secret changed or is no longer available. Reopen it to review the current source.
          </p>
        )}
        <form
          className="grid gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            const next = value.current?.value;
            if (!next) return;
            void save(() =>
              replace.savePrivate({
                id: secret.id,
                data: { expected: secret.revision, confirmImpact: true, value: next },
              }),
            );
          }}>
          <Label className="grid gap-2">
            New secret value
            <Input required type="password" autoComplete="new-password" ref={value} disabled={pending || blocked} />
          </Label>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={close} disabled={pending}>
              Cancel
            </Button>
            <Button type="submit" disabled={pending || blocked}>
              Replace for all
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function EditReference({
  secret,
  stale,
  close,
  pending,
  onSave,
}: EditProps & {
  pending: boolean;
  onSave: (input: ReturnType<typeof toExternalSecretInput>) => Promise<void>;
}) {
  const [confirming, setConfirming] = useState(false);
  const { credentials } = useCredentialsGroup([], true);
  const [input, setInput] = useState(() => toExternalSecretInput(secret));
  return (
    <>
      <EditExternalSecretDialog
        open
        input={input}
        providers={(credentials ?? []).filter((c) => c.canUse && c.usage === 'SecretProvider')}
        isPending={pending}
        stale={stale}
        onOpenChange={(open) => !open && !pending && close()}
        onInputChange={setInput}
        onSave={() => setConfirming(true)}
      />
      <ActionWithDialog
        open={confirming}
        onOpenChange={setConfirming}
        renderTrigger={false}
        name={secret.name}
        title="Update reference"
        icon={<Link2 />}
        description="This changes the reference for every consumer, including resources you cannot see."
        disabled={stale || pending}
        onClick={() => onSave(input)}
      />
    </>
  );
}
