import { useState } from 'react';
import { useBlocker, useSearchParams } from 'react-router';
import { useDraftUnloadWarning } from '@/lib/form-drafts';
import { FormShell } from '@/components/custom/form-builder';
import { ConfirmDialog } from '@/components/custom/confirm-delete-dialog';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import Loader from '@/components/ui/loader';
import { Button } from '@/components/ui/button';
import { workflowSchema } from '../config';
import { DesignerField } from './designer';
import { useWorkflowForm, type WorkflowFormState } from './useWorkflowForm';

export function AddWorkflowForm() {
  const [params] = useSearchParams();
  return <NewWorkflow key={params.get('duplicateFrom') ?? params.get('template') ?? 'new'} />;
}

function NewWorkflow() {
  const state = useWorkflowForm();
  if (state.loading) return <Loader />;
  if (state.missing || state.definitions.isError)
    return (
      <ResourceReadError page error={state.definitions.error ?? { status: 404 }} refetch={state.definitions.refetch} />
    );
  return <WorkflowForm mode="add" state={state} />;
}

export function WorkflowForm({ mode, state }: { mode: 'add' | 'edit'; state: WorkflowFormState }) {
  const { original, config, update, setUpdate, licensed, nodeTargets, base, yamlDirty, busy, stale, source } = state;
  const [generation, reset] = useState(0);
  const blocker = useBlocker(yamlDirty);
  useDraftUnloadWarning(yamlDirty || busy);
  const metadataChanged = config.name !== original.name || config.description !== original.description;
  const schema = workflowSchema(
    config,
    mode === 'add',
    metadataChanged,
    licensed,
    nodeTargets,
    state.problem,
    (set) => <DesignerField key={generation} state={state} set={set} />,
    yamlDirty,
  );
  return (
    <>
      {blocker.state === 'blocked' && (
        <ConfirmDialog
          open
          title="Discard YAML changes?"
          description="Your unapplied YAML edits will be discarded."
          confirmLabel="Discard"
          onOpenChange={(open) => {
            if (!open) blocker.reset();
          }}
          onConfirm={() => blocker.proceed()}
        />
      )}
      {stale && source && (
        <div role="alert" className="mb-3 text-sm">
          This workflow changed elsewhere. Reopen it before saving or running.{' '}
          <Button
            type="button"
            size="sm"
            variant="link"
            disabled={busy || yamlDirty}
            onClick={() => state.reset(source)}>
            Open latest version
          </Button>
        </div>
      )}
      <FormShell
        mode={mode}
        key={state.key + ':' + base?.version}
        original={original}
        schema={schema}
        update={update}
        setUpdate={setUpdate}
        onSave={state.saveDefinition}
        pending={busy}
        pendingChanges={(mode === 'add' && !!base) || state.dirty || yamlDirty}
        draftKey={'workflow:' + state.key}
        draftVersion={base?.version ?? 0}
        saveDisabledReason={state.disabledReason ?? ''}
        showValidationLink
        normalizeUpdate={(patch) =>
          Object.fromEntries(
            Object.entries(patch).filter(
              ([k, v]) => JSON.stringify(v) !== JSON.stringify(original[k as keyof typeof original]),
            ),
          )
        }
        onReset={() => {
          if (yamlDirty) return false;
          setUpdate({});
          reset((n) => n + 1);
        }}
      />
    </>
  );
}
