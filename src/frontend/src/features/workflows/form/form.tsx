import { useState } from 'react';
import { useSearchParams } from 'react-router';
import { containsCredential, maskFormSecrets, useDraftUnloadWarning } from '@/lib/form-drafts';
import { FormShell } from '@/components/custom/form-builder';
import { MonacoDiff } from '@/lib/monaco';
import { graphState, resolveDesignerInputs } from '../designer';
import { option } from '../settings';
import { workflowYaml, yamlDocument } from '../yaml-definition';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import Loader from '@/components/ui/loader';
import { Button } from '@/components/ui/button';
import { workflowSchema } from '../config';
import { DesignerField } from './designer';
import { useWorkflowForm, type WorkflowFormState } from './useWorkflowForm';

export function AddWorkflowForm() {
  const [params] = useSearchParams();
  return <NewWorkflow key={params.get('duplicateFrom') ?? 'new'} />;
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
  const sensitiveYaml = typeof update.yamlSource === 'string' && containsCredential(update.yamlSource);
  useDraftUnloadWarning(busy || sensitiveYaml);
  const document = state.yaml
    ? yamlDocument(
        state.draft,
        {
          ...nodeTargets.options,
          stacks: state.details.candidates.map(option),
          policies: state.details.eligible,
          rules: state.alerts.catalog.map((rule) => ({
            ...option(rule),
            type: rule.type,
            stackIds: rule.stackIds,
          })),
        },
        update.yamlSource,
      )
    : undefined;
  const metadataChanged = config.name !== original.name || config.description !== original.description;
  const schema = workflowSchema(
    config,
    mode === 'add',
    metadataChanged,
    licensed,
    nodeTargets,
    yamlDirty ? document?.issue?.message : state.emptyDesigner ? undefined : state.problem,
    (set) => <DesignerField key={generation} state={state} set={set} document={document} />,
    yamlDirty,
  );
  return (
    <>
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
        saveDisabledReason={
          yamlDirty && document?.issue ? 'Fix the YAML errors before saving.' : (state.disabledReason ?? '')
        }
        showValidationLink={!state.emptyDesigner || state.dirty}
        prepareDraft={(patch) =>
          patch.yamlSource !== undefined && state.reviewed && !patch.reviewed && !containsCredential(patch.yamlSource)
            ? { ...patch, reviewed: state.reviewed }
            : patch
        }
        preparePreview={({ reviewed: _reviewed, ...fields }) => {
          if (yamlDirty) return { tagIds: fields.tagIds };
          if (!fields.steps.some((step) => step.inputMatching)) return fields;
          const { graph } = resolveDesignerInputs(graphState(fields.steps), nodeTargets.options);
          return {
            ...fields,
            steps: fields.steps.map(({ inputMatching: _matching, ...step }) =>
              _matching ? { ...step, bindings: graph.find((link) => link.id === step.id)?.inputs } : step,
            ),
          };
        }}
        renderPreview={
          yamlDirty && document
            ? (settings) => (
                <>
                  <MonacoDiff
                    language="yaml"
                    format="text"
                    original={maskFormSecrets(
                      mode === 'edit' && base
                        ? workflowYaml({ ...base, positions: graphState(original.steps).positions }, document.catalog)
                        : '',
                    )}
                    modified={maskFormSecrets(document.source)}
                  />
                  {settings}
                </>
              )
            : undefined
        }
        normalizeUpdate={(patch) =>
          Object.fromEntries(
            Object.entries(patch).filter(
              ([k, v]) =>
                (k !== 'yamlSource' || typeof v === 'string') &&
                JSON.stringify(v) !== JSON.stringify(original[k as keyof typeof original]),
            ),
          )
        }
        onReset={() => {
          state.setYaml(state.yaml);
          state.setYamlTargets(undefined);
          setUpdate({});
          reset((n) => n + 1);
        }}
      />
    </>
  );
}
