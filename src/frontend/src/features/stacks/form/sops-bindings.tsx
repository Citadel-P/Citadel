import { useEffectEvent, useLayoutEffect, useState } from 'react';
import { LoaderCircle } from 'lucide-react';
import { ResourceBindingScope, type HostFilesView, type StackSpec, type StackView } from '@/api/generated/api.types';
import { DialogDescription } from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import {
  SopsBindingEditor,
  SopsBindingsTab,
  SopsCredentialRequired,
  SopsSetupInstructions,
  type SopsDialog,
} from '@/features/bindings/sops';
import { useMutate, useRead } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';
import type { StackInput } from './form';
import { useSopsActor } from './hooks/useStackFileAccess';
import { useStackGitRevision } from './git-source-fields';
import type { StackSnapshot } from './hooks/useStackGroup';
import { pendingSops, sopsDestination, useSopsReview } from './hooks/useSopsReview';
import { SopsPanel } from './sops';

export function SopsRequired({ stack }: { stack: StackView }) {
  return <SopsCredentialRequired allowed={!!useSopsActor(stack)} />;
}

const setupInstructions = {
  WebEditor: 'Upload a SOPS-encrypted dotenv file under Files in Config.',
  Git: 'In Config, add the encrypted file’s repository path to Compose Env Files or upload it under Files.',
  Host: 'In Config, select the encrypted file under Project environment or reference it in a service’s env_file.',
};

export function StackBindingsTab({ resource: stack }: { resource: StackView }) {
  const actor = useSopsActor(stack);
  const { spec, platformId } = stack;
  const config = stack.capabilities?.canViewResourceBindings && platformId ? spec?.sops : undefined;
  const paths = actor ? (config?.files.map((f) => f.path) ?? []) : [];
  const target = spec && sopsDestination(spec, platformId, spec.$type === 'Host' ? spec.host.target : undefined);
  return (
    <SopsBindingsTab scope={ResourceBindingScope.Stack} resource={stack} actor={actor} paths={paths} target={target}>
      {(dialog) =>
        !spec || !platformId || (dialog.mode === 'add' && spec.$type !== 'Host' && !config?.files.length) ? (
          <SetupInstructions source={spec?.$type} onClose={dialog.onClose} />
        ) : (
          <SavedBinding stack={stack} spec={spec} platformId={platformId} dialog={dialog} />
        )
      }
    </SopsBindingsTab>
  );
}

function SetupInstructions({ source, onClose }: { source?: StackSpec['$type']; onClose: () => void }) {
  return (
    <SopsSetupInstructions onClose={onClose}>
      {source
        ? `${setupInstructions[source]} Save the Stack, then return to Bindings to connect an age credential.`
        : 'Open Config to check this Stack’s encrypted environment files.'}
    </SopsSetupInstructions>
  );
}

type BindingProps = {
  stack: StackView;
  platformId: string;
  spec: StackSpec;
  dialog: SopsDialog;
};

function SavedBinding(props: BindingProps) {
  const {
    stack,
    spec,
    dialog: { mode },
  } = props;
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
  return <BindingEditor key={hostRevision} {...props} commit={commit} />;
}

function BindingEditor({
  dialog,
  stack: { id: stackId, rowVersion },
  platformId,
  spec,
  commit,
}: BindingProps & { commit?: string }) {
  const { mode, onTestStart, onClose, onSaved } = dialog;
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

  const update = useMutate('updateStack', {
    onSuccess: (_, { data }) => onSaved(data.spec?.sops?.credentialId),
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
  const save = () => {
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
  if (needsHost && !host)
    return (
      <DialogDescription role="status" className="flex items-center gap-2">
        <LoaderCircle aria-hidden className="size-4 motion-safe:animate-spin" />
        Checking host files…
      </DialogDescription>
    );
  if (mode === 'add' && !sops.panel.review.selected.length)
    return <SetupInstructions source={spec.$type} onClose={onClose} />;
  return (
    <SopsBindingEditor
      dialog={dialog}
      pending={update.isPending}
      changed={changed}
      save={next && (removing || !sops.blocked) ? save : undefined}>
      <SopsPanel model={sops.panel} set={setDraft} />
    </SopsBindingEditor>
  );
}
