import { useEffectEvent, useLayoutEffect, useState } from 'react';
import { FileLock2, Pencil, ShieldCheck, Unlink } from 'lucide-react';
import { toast } from 'sonner';
import { Link } from 'react-router';
import { AlertMessage } from '@/components/custom/alert-message';
import { ResourceBindingScope, type HostFilesView, type StackSpec, type StackView } from '@/api/generated/api.types';
import { DropdownActions } from '@/components/custom/dropdown-with-dialog';
import { ResourceBindingsTab } from '@/components/custom/resource-bindings-tab';
import type { EncryptedFileBinding } from '@/components/custom/resource-bindings-table';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { DropdownMenuItem } from '@/components/ui/dropdown-menu';
import { useQueryClient } from '@tanstack/react-query';
import { CredentialPicker } from '@/features/credentials/picker';
import { invalidateCredentials } from '@/features/credentials/queries';
import { useWorkloadReconciliation } from '@/hooks/useWorkloadReconciliation';
import { useMutate, useRead } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';
import { hasCapability } from '@/lib/resource-capabilities';
import type { StackInput } from './form';
import { useSopsActor } from './hooks/useStackFileAccess';
import { useStackGitRevision } from './git-source-fields';
import type { StackSnapshot } from './hooks/useStackGroup';
import { pendingSops, sopsDestination, useSopsReview } from './hooks/useSopsReview';
import { SopsPanel } from './sops';

export function SopsRequired({ stack }: { stack: StackView }) {
  const allowed = useSopsActor(stack);
  return (
    <AlertMessage
      type="warning"
      title="SOPS credential required"
      defaultExpanded
      action={
        allowed && (
          <Link className="table-link" to="#bindings">
            Configure binding
          </Link>
        )
      }>
      {allowed
        ? 'Connect an age credential before deployment using Bindings → Add Binding → Encrypted environment file (SOPS).'
        : 'An authorized user must connect an age credential before deployment.'}
    </AlertMessage>
  );
}

const setupInstructions = {
  WebEditor: 'Upload a SOPS-encrypted dotenv file under Files in Config.',
  Git: 'In Config, add the encrypted file’s repository path to Compose Env Files or upload it under Files.',
  Host: 'In Config, select the encrypted file under Project environment or reference it in a service’s env_file.',
};

const chooseCredential = 'Choose one age credential for all encrypted files in this Stack.';
const dialogs = {
  add: { title: 'Add encrypted environment file', description: chooseCredential },
  edit: { title: 'Edit encrypted file binding', description: chooseCredential },
  test: {
    title: 'Test SOPS access',
    description: 'Verify that the connected credential can decrypt these files without showing their values.',
  },
  remove: {
    title: 'Remove SOPS binding?',
    description:
      'Deployment will be blocked until you reconnect a credential. The encrypted files, saved credential and running containers will stay unchanged.',
  },
};
type Mode = keyof typeof dialogs;

export function StackBindingsTab({ resource: stack }: { resource: StackView }) {
  const [dialog, setDialog] = useState<{ key: string; mode: Mode }>();
  const actor = useSopsActor(stack);
  const { spec, platformId } = stack;
  const config = stack.capabilities?.canViewResourceBindings && platformId ? spec?.sops : undefined;
  const credentialId = config?.credentialId;
  const paths = actor ? (config?.files.map((f) => f.path) ?? []) : [];
  const target = spec && sopsDestination(spec, platformId, spec.$type === 'Host' ? spec.host.target : undefined);
  // Fence the dialog to one actor and revision without resetting ordinary binding drafts.
  const key = [actor, stack.id, stack.rowVersion].join('/');
  const mode = dialog?.key === key ? dialog.mode : undefined;
  const open = (mode: Mode) => setDialog({ key, mode });
  const close = () => setDialog(undefined);
  const encryptedFile: EncryptedFileBinding | undefined = credentialId
    ? {
        id: 'sops/' + stack.id,
        kind: 'Encrypted file',
        name: paths[0] ?? 'Restricted file',
        additionalFiles: paths.slice(1),
        source: (
          <span className="inline-flex max-w-64 items-center gap-1.5 text-xs">
            SOPS
            {actor && target && (
              <>
                <span className="text-muted-foreground">·</span>
                <CredentialPicker
                  summary
                  usage="Sops"
                  target={target}
                  value={{ kind: 'Credential', credentialId }}
                  onChange={() => undefined}
                />
              </>
            )}
          </span>
        ),
        menu: actor && (
          <DropdownActions
            items={[
              { id: 'edit', label: 'Edit', icon: <Pencil />, onClick: () => open('edit') },
              { id: 'test', label: 'Test access', icon: <ShieldCheck />, onClick: () => open('test') },
              {
                id: 'remove',
                label: 'Remove binding',
                icon: <Unlink />,
                danger: true,
                separatorBefore: true,
                onClick: () => open('remove'),
              },
            ]}
          />
        ),
      }
    : undefined;
  return (
    <>
      <ResourceBindingsTab
        scope={ResourceBindingScope.Stack}
        resourceId={stack.id}
        disabled={!hasCapability(stack, 'canWrite')}
        additionalBindingItem={
          actor && (
            <DropdownMenuItem onSelect={() => open(credentialId ? 'edit' : 'add')}>
              <FileLock2 />
              Encrypted environment file (SOPS)
            </DropdownMenuItem>
          )
        }
        encryptedFile={encryptedFile}
      />
      {actor && platformId && mode && (mode === 'add' ? !credentialId : !!credentialId) && (
        <Dialog open onOpenChange={close}>
          <DialogContent>
            <DialogHeader>
              <DialogTitle icon={FileLock2}>{dialogs[mode].title}</DialogTitle>
            </DialogHeader>
            {!spec || (mode === 'add' && spec.$type !== 'Host' && !config?.files.length) ? (
              <SetupInstructions source={spec?.$type} onClose={close} />
            ) : (
              <SavedBinding key={key} stack={stack} spec={spec} platformId={platformId} mode={mode} onClose={close} />
            )}
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}

function SetupInstructions({ source, onClose }: { source?: StackSpec['$type']; onClose: () => void }) {
  return (
    <>
      <DialogDescription>
        {source
          ? `${setupInstructions[source]} Save the Stack, then return to Bindings to connect an age credential.`
          : 'Open Config to check this Stack’s encrypted environment files.'}
      </DialogDescription>
      <DialogFooter>
        <Button type="button" size="sm" variant="outline" onClick={onClose}>
          Cancel
        </Button>
        <Button asChild size="sm">
          <Link to="#config" onClick={onClose}>
            Go to Config
          </Link>
        </Button>
      </DialogFooter>
    </>
  );
}

type BindingProps = {
  stack: StackView;
  platformId: string;
  spec: StackSpec;
  mode: Mode;
  onClose: () => void;
};

function SavedBinding(props: BindingProps) {
  const { stack, spec, mode } = props;
  const [testRequested, setTestRequested] = useState(mode === 'test');
  const git = spec.$type === 'Git' ? spec : undefined;
  const { commit } = useStackGitRevision(
    git?.gitRepoId,
    git?.branch,
    git?.commitSha,
    mode !== 'remove' && !git?.commitSha,
  );
  const { data, dataUpdatedAt } = useRead<'getStack', StackSnapshot>(
    'getStack',
    { stackId: stack.id },
    { enabled: false },
  );
  const hostRevision = mode !== 'remove' && spec.$type === 'Host' ? (data?.hostFilesUpdatedAt ?? dataUpdatedAt) : 0;
  return (
    <BindingEditor
      key={hostRevision}
      {...props}
      onTestStart={testRequested ? () => setTestRequested(false) : undefined}
      commit={commit}
    />
  );
}

function BindingEditor({
  mode,
  onTestStart,
  onClose,
  stack: { id: stackId, rowVersion },
  platformId,
  spec,
  commit,
}: BindingProps & { commit?: string; onTestStart?: () => void }) {
  const removing = mode === 'remove';
  // Disconnect only the stored binding. It must work even when the host is offline.
  const needsHost = !removing && spec.$type === 'Host';
  const [draft, setDraft] = useState<Partial<StackInput>>({});
  const [host, setHost] = useState<HostFilesView>();
  const [error, setError] = useState('');
  const [attempt, retry] = useState(0);
  const read = useMutate('hostStackFiles', { meta: { suppressErrorToast: true } });
  // Request the current revision and file metadata only. Core checks that
  // revision again on both review and save.
  const loadHost = useEffectEvent((signal: AbortSignal) =>
    read.savePrivate({ platformId, data: { action: 'Read', stackId }, params: { signal } }),
  );
  useLayoutEffect(() => {
    if (!needsHost) return;
    const controller = new AbortController();
    const { signal } = controller;
    void loadHost(signal).then(
      ({ data }) => {
        if (signal.aborted) return;
        setHost(data);
        setError(data.problem ?? '');
      },
      (e) => {
        if (!signal.aborted) setError(requestErrorMessage(e));
      },
    );
    return () => controller.abort();
  }, [needsHost, attempt]);

  const client = useQueryClient();
  const reconcile = useWorkloadReconciliation('Stack', stackId);
  const update = useMutate('updateStack', {
    onSuccess: (_, { data }) => {
      const credentials = [spec.sops?.credentialId, data.spec?.sops?.credentialId].filter((id): id is string => !!id);
      void invalidateCredentials(client, credentials);
      reconcile();
      toast.success(removing ? 'SOPS binding removed' : mode === 'add' ? 'SOPS binding added' : 'SOPS binding updated');
    },
  });
  const sops = useSopsReview({
    stackId,
    platformId,
    rowVersion,
    mode: mode === 'test' ? 'test' : 'edit',
    commit,
    host,
    spec: { ...spec, sops: draft.spec?.sops ?? spec.sops },
    previouslyProtected: !!spec.sops?.approval,
    editingHost: false,
    canMap: false,
    access: 0,
    onTestStart,
    permitted: !removing,
    disabled: update.isPending,
  });
  // Disconnect the credential while keeping the files and destinations pending.
  const next = removing && spec.sops ? pendingSops(spec.sops.files) : sops.verified;
  const changed = !!draft.spec || sops.needsSave;
  const canSave = !!next && !update.isPending && (removing || (changed && !sops.blocked));
  const save = () => {
    if (!canSave) return;
    update.mutate(
      {
        stackId,
        data: {
          rowVersion,
          spec: { $type: spec.$type, sops: next, ...(host && { revision: host.revision }) },
        },
      },
      { onSuccess: onClose },
    );
  };
  if (error)
    return (
      <DialogDescription role="alert" className="flex items-center gap-2 text-destructive">
        {error}
        <Button type="button" variant="outline" size="sm" onClick={() => retry((n) => n + 1)}>
          Retry
        </Button>
      </DialogDescription>
    );
  if (needsHost && !host) return <DialogDescription role="status">Checking host files…</DialogDescription>;
  if (mode === 'add' && !sops.panel.review.selected.length)
    return <SetupInstructions source={spec.$type} onClose={onClose} />;
  const testOnly = mode === 'test' && !changed;
  return (
    <>
      <DialogDescription>{dialogs[mode].description}</DialogDescription>
      {removing ? (
        <ul className="grid gap-1 font-mono text-xs break-all">
          {spec.sops?.files.map(({ path }) => (
            <li key={path}>{path}</li>
          ))}
        </ul>
      ) : (
        <SopsPanel model={sops.panel} set={setDraft} />
      )}
      <DialogFooter>
        <Button type="button" size="sm" variant="outline" disabled={update.isPending} onClick={onClose}>
          {testOnly ? 'Done' : 'Cancel'}
        </Button>
        {!testOnly && (
          <Button
            type="button"
            size="sm"
            variant={removing ? 'destructive' : 'default'}
            disabled={!canSave}
            onClick={save}>
            {removing ? 'Remove binding' : mode === 'add' ? 'Add binding' : 'Save changes'}
          </Button>
        )}
      </DialogFooter>
    </>
  );
}
