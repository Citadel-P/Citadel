import { CitadelIcons } from '@/lib/icons';
import { CalendarClock, ClipboardList, Terminal, TestTube2 } from 'lucide-react';
import { useReconcileScript } from '../cache';
import {
  ScriptInput,
  RunInput,
  AuthorizedScript,
  WebhookConfig,
  LicenseCapability,
  LookupResourceType,
  ResourceControlState,
  UpdateScriptInput,
} from '@/api/generated/api.types';
import {
  formEditorClass,
  FieldNumber,
  defineField,
  defineGroupField,
  defineSection,
  FieldInput,
  FieldSwitch,
  FieldTextArea,
  FormShell,
} from '@/components/custom/form-builder';
import { ResourceSelectorField } from '@/components/custom/common';
import { TimezoneSelectField } from '@/components/custom/timezone-select';
import { normalizeRunWebhook, runWebhookGroup } from '@/components/custom/run-webhook';
import { Button } from '@/components/ui/button';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { ResourceTagSelector } from '@/features/tags/components';
import { MonacoEditor } from '@/lib/monaco';
import { useMutate, useRead, useSaveResource } from '@/lib/hooks';
import { useTaskSheet } from '@/lib/atoms';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useParams, useSearchParams } from 'react-router';
import { useConfigurationCopyReview } from '@/components/custom/use-configuration-copy-review';
import { AlertMessage } from '@/components/custom/alert-message';
import { LicensedFeatureLabel } from '@/components/custom/license-feature-indicator';
import { DescribedSelect } from '@/components/custom/described-select';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { ScriptInputsDialog } from '../run-inputs';
import { defaultsError, isDraftInput, parameterError, parameters, toContract, type Parameter } from '../contract';
import { ScriptEditor } from './script-editor';
import { useDetectedOutputs } from '../hooks/useDetectedOutputs';

type ScriptFormValue = Omit<ScriptInput, 'runAsActorId' | 'contract'> & {
  id?: string;
  inputs: Parameter[];
  autoInputs?: boolean;
  runAsActorId: string;
  webhook: WebhookConfig | null;
  tagIds?: string[] | null;
};

const executorOptions = [
  { value: 'Core', label: 'Core', description: 'Run on the Citadel Core server.' },
  { value: 'Agent', label: 'Specific agent', description: 'Always run on the agent you select.' },
  {
    value: 'Automatic',
    label: 'Automatic',
    description: 'Let Citadel choose an eligible agent with available capacity.',
  },
] as const;

const DEFAULT_CODE = `console.log("Script run", run.id);

const result = await citadel.deployments.listDeployments();
console.log("Deployments:", result?.deployments?.length ?? 0);
`;

const emptyScript = (timeoutSeconds?: number): ScriptFormValue => ({
  name: '',
  description: '',
  code: DEFAULT_CODE,
  defaultArgsJson: '{}',
  inputs: [],
  enabled: true,
  scheduleEnabled: false,
  scheduleCron: '',
  scheduleTimeZone: 'UTC',
  webhook: { enabled: false },
  timeoutSeconds,
  alertOnFailure: false,
  runAsActorId: '',
  executor: { kind: 'Core' },
  tagIds: [],
});

export function ScriptForm({
  mode,
  resource,
  metadataChanged,
  disabled,
}: {
  mode: 'add' | 'edit';
  resource?: AuthorizedScript;
  metadataChanged?: boolean;
  disabled?: boolean;
}) {
  const { id } = useParams();
  const [searchParams] = useSearchParams();
  const duplicateFrom = mode === 'add' ? searchParams.get('duplicateFrom') : null;
  const loadedDuplicate = useRef<string | null>(null);
  const { data: duplicateData, isFetching: duplicateLoading } = useRead(
    'getScriptDuplicateDraft',
    { id: duplicateFrom ?? '' },
    { enabled: !!duplicateFrom },
  );
  const duplicate = duplicateData?.data;
  const { open: openSheet } = useTaskSheet('Script');
  const reconcile = useReconcileScript();
  const createScript = useMutate('createScript', { onSuccess: () => reconcile() });
  const updateScript = useMutate('updateScript', { onSuccess: (_, { id }) => reconcile(id) });
  const [update, setUpdate] = useState<Partial<ScriptFormValue>>({});
  const [testing, setTesting] = useState(false);
  useEffect(() => {
    if (!duplicateFrom || !duplicate || loadedDuplicate.current === duplicateFrom) return;
    loadedDuplicate.current = duplicateFrom;
    const { contract, ...draft } = duplicate.draft;
    setUpdate({
      ...draft,
      inputs: parameters(contract?.inputs),
      runAsActorId: '',
      webhook: null,
    });
  }, [duplicateFrom, duplicate]);
  const copyReview = useConfigurationCopyReview<ScriptFormValue>({
    title: 'Review script copy',
    sourceName: duplicate?.sourceName ?? '',
    describe: (payload) => ({
      name: payload.name,
      activation: 'The script starts disabled, with its schedule and webhook off. It runs as you when enabled.',
      warning:
        'Check the code and arguments for resource IDs, URLs and credentials that still target the original systems.',
      exclusions: 'Excludes run history, access grants and webhook credentials.',
    }),
  });
  const { hasCapability: hasLicenseCapability } = useLicenseEntitlements();
  const automatedOperationsEnabled = hasLicenseCapability(LicenseCapability.AutomatedOperations);

  const execution = useRead('getApplicationInfo');
  const defaults = execution.data?.data.scriptExecution;
  const original = useMemo(
    () => toFormValue(resource, defaults?.defaultTimeoutSeconds),
    [resource, defaults?.defaultTimeoutSeconds],
  );
  const current = useMemo(() => ({ ...original, ...update }), [original, update]);
  const currentScheduleEnabled = update.scheduleEnabled ?? original.scheduleEnabled;
  const inputsChanged = JSON.stringify(current.inputs) !== JSON.stringify(original.inputs);
  // Opening an existing Script must never restrict a free-form webhook
  // or turn a previously optional argument into a required one.
  const autoInputs =
    current.autoInputs ??
    (!duplicateFrom &&
      !current.webhook?.enabled &&
      (mode === 'add' ||
        current.inputs.some(isDraftInput) ||
        (original.inputs.length > 0 && current.code !== original.code)));
  const detected = useDetectedOutputs(current.code, current.inputs, resource, inputsChanged, disabled);
  const { defaultIssue, showInputIssue, testArgsIssue } = useMemo(() => {
    const testArgsIssue = defaultsError(current.defaultArgsJson, current.inputs, false);
    const defaultIssue =
      currentScheduleEnabled && !testArgsIssue
        ? defaultsError(current.defaultArgsJson, current.inputs, true)
        : testArgsIssue;
    const showInputIssue =
      !!defaultIssue && current.inputs.length > 0 && !defaultsError(current.defaultArgsJson, [], false);
    return { defaultIssue, showInputIssue, testArgsIssue };
  }, [current.defaultArgsJson, current.inputs, currentScheduleEnabled]);
  const testDisabledReason =
    resource?.capabilities?.canExecute !== true
      ? 'Execute permission is required to test this Script.'
      : resource.controlState === ResourceControlState.Processing
        ? 'Wait for the current run to finish.'
        : !current.code.trim()
          ? 'Code is required to test this Script.'
          : inputsChanged
            ? 'Save input changes before testing.'
            : (detected.issue ?? testArgsIssue ?? undefined);

  const refreshData = useCallback(() => {
    localStorage.removeItem(`script:${id ?? 'new'}`);
  }, [id]);

  const { save: handleSave, isPending } = useSaveResource<ScriptFormValue, any>({
    mode,
    basePath: 'scripts',
    entityName: 'Script',
    onCreate: (payload) => createScript.mutateAsync({ data: toCreateInput(payload) } as any),
    onUpdate: (payload) => updateScript.mutateAsync({ id: id!, data: toUpdateInput(payload, update) } as any),
    onRefresh: refreshData,
  });

  const handleTestDraft = useCallback(
    (overrides?: Record<string, unknown>) => {
      if (mode !== 'edit' || !id || testDisabledReason) return;
      if (current.inputs.length && !overrides) {
        setTesting(true);
        return;
      }

      const payload: RunInput = {
        argsJson: overrides
          ? { ...JSON.parse(current.defaultArgsJson?.trim() || '{}'), ...overrides }
          : current.defaultArgsJson?.trim() || '{}',
        ...(current.code !== original.code ? { code: current.code } : {}),
      };

      openSheet({
        kind: 'scriptRun',
        payload: {
          id,
          name: current.name?.trim() || resource?.name || 'Script',
          mode: 'test',
          ...payload,
        },
      });
    },
    [
      current.name,
      current.code,
      current.defaultArgsJson,
      current.inputs,
      original.code,
      testDisabledReason,
      id,
      mode,
      openSheet,
      resource?.name,
    ],
  );

  const schema = useMemo(
    () => ({
      Script: defineSection<ScriptFormValue>({
        title: '',
        items: [
          defineGroupField<ScriptFormValue>({
            id: 'identity',
            navigation: { icon: ClipboardList },
            label: 'Identity',
            items:
              mode === 'add'
                ? [
                    defineField({
                      key: 'name',
                      label: 'Name',
                      required: true,
                      inlineDescription: true,
                      description: 'Stable name used in Citadel activity and run history.',
                      render: (value, set) => (
                        <FieldInput
                          value={value ?? ''}
                          placeholder="restart-stale-services"
                          onChange={(name) => set({ name })}
                        />
                      ),
                    }),
                    defineField({
                      key: 'description',
                      label: 'Description',
                      inlineDescription: true,
                      description: 'Optional note shown in the script header.',
                      render: (value, set) => (
                        <FieldTextArea
                          markdown
                          value={value ?? ''}
                          placeholder="Restart stale services after maintenance"
                          onChange={(description) => set({ description })}
                        />
                      ),
                    }),
                    defineField({
                      key: 'tagIds',
                      label: 'Tags',
                      render: (value, set) => (
                        <ResourceTagSelector
                          showAddLabel
                          value={value}
                          disabled={disabled}
                          onChange={(tagIds) => set({ tagIds })}
                        />
                      ),
                    }),
                  ]
                : [
                    defineField({
                      key: 'enabled',
                      label: 'Enabled',
                      inlineDescription: true,
                      description: 'Allow manual runs and configured schedule or webhook triggers.',
                      render: (value, set) => (
                        <FieldSwitch
                          checked={value ?? false}
                          id="script-enabled"
                          onChange={(enabled) => set({ enabled })}
                          disabled={disabled || !!duplicateFrom}
                        />
                      ),
                    }),
                  ],
          }),
          defineGroupField<ScriptFormValue>({
            id: 'script',
            navigation: { icon: CitadelIcons.Script },
            label: 'Script',
            description: 'TypeScript executed by Deno with Citadel helpers available as globals.',
            items: [
              ...(mode === 'add'
                ? [
                    defineField<ScriptFormValue, 'enabled'>({
                      key: 'enabled',
                      label: 'Enabled',
                      inlineDescription: true,
                      description: 'Allow manual runs and configured schedule or webhook triggers.',
                      render: (value, set) => (
                        <FieldSwitch
                          checked={value ?? false}
                          id="script-enabled"
                          onChange={(enabled) => set({ enabled })}
                          disabled={disabled || !!duplicateFrom}
                        />
                      ),
                    }),
                  ]
                : []),
              defineField({
                key: 'code',
                label: 'Code',
                required: true,
                dirtyKey: inputsChanged ? 'inputs' : 'code',
                hideValidationMessage: !!current.code.trim(),
                validate: (value) =>
                  !String(value ?? '').trim()
                    ? 'Code is required'
                    : (parameterError(current.inputs) ?? detected.issue ?? null),
                render: (value, set) => (
                  <div className="flex flex-col gap-2">
                    <ScriptEditor
                      code={value ?? ''}
                      inputSession={`${id ?? 'new'}:${update.code !== undefined}`}
                      inputs={current.inputs}
                      autoInputs={autoInputs}
                      defaultArgsJson={current.defaultArgsJson}
                      defaultIssue={showInputIssue ? defaultIssue : null}
                      disabled={disabled}
                      onChange={set}
                      onCode={(code) => set({ code })}
                      detected={detected}
                      saved={resource?.contract?.outputs}
                    />
                    {mode === 'edit' && (
                      <div className="flex justify-end">
                        <TestDraftButton disabledReason={testDisabledReason} onClick={() => handleTestDraft()} />
                      </div>
                    )}
                  </div>
                ),
              }),
              defineField({
                key: 'defaultArgsJson',
                label: 'Default Args',
                inlineDescription: true,
                description:
                  'Provide defaults as a JSON object. Declared inputs without a default are required at run time.',
                hideValidationMessage: showInputIssue,
                validate: () => defaultIssue,
                render: (value, set) => (
                  <MonacoEditor
                    className={formEditorClass}
                    value={value ?? '{}'}
                    language="json"
                    filename="args.json"
                    minHeight={140}
                    folding
                    readOnly={disabled}
                    onValueChange={(defaultArgsJson) => set({ defaultArgsJson })}
                  />
                ),
              }),
            ],
          }),
        ],
      }),
      Execution: defineSection<ScriptFormValue>({
        title: 'Execution',
        items: [
          defineGroupField<ScriptFormValue>({
            id: 'runtime',
            navigation: { icon: Terminal },
            label: 'Runtime',
            items: [
              defineField({
                key: 'executor',
                label: 'Run on',
                inlineDescription: true,
                description: 'Choose where this script runs.',
                validate: (value) => {
                  if (value?.kind === 'Agent' && !value.agentId) return 'Select an agent';
                  return null;
                },
                render: (value, set) => (
                  <div className="flex flex-col gap-2">
                    <DescribedSelect
                      value={value?.kind ?? 'Core'}
                      disabled={disabled}
                      onValueChange={(kind) =>
                        set({
                          executor:
                            kind === 'Agent'
                              ? { kind: 'Agent', agentId: '' }
                              : { kind: kind === 'Automatic' ? 'Automatic' : 'Core' },
                        })
                      }
                      options={executorOptions.map((option) => {
                        const locked = option.value === 'Automatic' && !automatedOperationsEnabled;
                        return {
                          ...option,
                          disabled: locked,
                          label: (
                            <LicensedFeatureLabel requiredLicense={locked ? 'Team' : undefined}>
                              {option.label}
                            </LicensedFeatureLabel>
                          ),
                        };
                      })}
                      aria-label="Run on"
                      className="w-full max-w-lg"
                    />
                    {value?.kind === 'Automatic' && !automatedOperationsEnabled && (
                      <p className="text-sm text-muted-foreground">
                        Automatic requires Team. Choose Core or a specific agent to run this script.
                      </p>
                    )}
                    {value?.kind === 'Agent' && (
                      <ResourceSelectorField
                        targetType={LookupResourceType.ScriptAgent}
                        selected={value.agentId}
                        disabled={disabled}
                        placeholder="Select agent"
                        onSelect={(agent) => set({ executor: { kind: 'Agent', agentId: agent?.id ?? '' } })}
                      />
                    )}
                  </div>
                ),
              }),
              defineField({
                key: 'runAsActorId',
                label: 'Run as',
                inlineDescription: true,
                description: 'Permissions are evaluated at run time for this identity.',
                render: (value, set) => (
                  <ResourceSelectorField
                    targetType={LookupResourceType.RunAsActor}
                    selected={value ?? undefined}
                    placeholder="Current user"
                    disabled={disabled || !!duplicateFrom}
                    onSelect={(actor) => set({ runAsActorId: actor?.id ?? '' })}
                  />
                ),
              }),
              defineField({
                key: 'timeoutSeconds',
                label: 'Timeout',
                required: mode === 'edit',
                inlineDescription: true,
                description: 'Maximum run duration in seconds.',
                validate: (value) => {
                  if (value == null && mode === 'add') return null; // Omitted API timeout uses the active server default.
                  const n = Number(value);
                  if (!Number.isInteger(n) || n < 1) return 'Timeout must be at least 1 second';
                  if (defaults && n > defaults.maximumTimeoutSeconds)
                    return `Timeout must not exceed ${defaults.maximumTimeoutSeconds} seconds`;
                  return null;
                },
                render: (value, set) => (
                  <FieldNumber
                    unit="s"
                    min={1}
                    max={defaults?.maximumTimeoutSeconds}
                    value={value ?? defaults?.defaultTimeoutSeconds}
                    placeholder={defaults ? String(defaults.defaultTimeoutSeconds) : 'Server default'}
                    disabled={disabled}
                    onChange={(timeoutSeconds) => set({ timeoutSeconds })}
                  />
                ),
              }),
              defineField({
                key: 'alertOnFailure',
                label: 'Alert On Failure',
                inlineDescription: true,
                description: 'Record failed and timed-out runs as alert-worthy events.',
                render: (value, set) => (
                  <FieldSwitch
                    checked={value ?? false}
                    id="script-alert-on-failure"
                    onChange={(alertOnFailure) => set({ alertOnFailure })}
                    disabled={disabled}
                  />
                ),
              }),
            ],
          }),
        ],
      }),
      Triggers: defineSection<ScriptFormValue>({
        title: 'Triggers',
        items: [
          defineGroupField<ScriptFormValue>({
            id: 'schedule',
            navigation: { icon: CalendarClock },
            label: 'Schedule',
            description: 'Run this script automatically from a cron expression.',
            requiredLicense: automatedOperationsEnabled ? undefined : 'Team',
            items: [
              defineField({
                key: 'scheduleEnabled',
                label: 'Enabled',
                render: (value, set) => (
                  <FieldSwitch
                    checked={value ?? false}
                    id="script-schedule-enabled"
                    onChange={(scheduleEnabled) => set({ scheduleEnabled })}
                    disabled={disabled || !!duplicateFrom || !automatedOperationsEnabled}
                  />
                ),
              }),
              defineField({
                key: 'scheduleCron',
                label: 'Cron',
                required: currentScheduleEnabled,
                disabled: !currentScheduleEnabled,
                validate: (value) =>
                  currentScheduleEnabled && !String(value ?? '').trim()
                    ? 'Cron is required when schedule is enabled'
                    : null,
                render: (value, set) => (
                  <FieldInput
                    value={value ?? ''}
                    placeholder="*/15 * * * *"
                    disabled={disabled || !currentScheduleEnabled || !automatedOperationsEnabled}
                    onChange={(scheduleCron) => set({ scheduleCron })}
                  />
                ),
              }),
              defineField({
                key: 'scheduleTimeZone',
                label: 'Time Zone',
                required: currentScheduleEnabled,
                disabled: !currentScheduleEnabled,
                render: (value, set) => (
                  <TimezoneSelectField
                    value={value ?? 'UTC'}
                    disabled={disabled || !currentScheduleEnabled || !automatedOperationsEnabled}
                    onChange={(scheduleTimeZone) => set({ scheduleTimeZone })}
                    className="w-full min-w-0 max-w-lg"
                  />
                ),
              }),
            ],
          }),
          runWebhookGroup({
            resourceType: 'script',
            resourceId: id,
            description: 'Allow a Git webhook to queue this script through the shared listener.',
            automatedOperationsEnabled,
            disabled,
            duplicating: !!duplicateFrom,
          }),
        ],
      }),
    }),
    [
      automatedOperationsEnabled,
      currentScheduleEnabled,
      autoInputs,
      current.code,
      update.code,
      current.inputs,
      current.defaultArgsJson,
      defaultIssue,
      showInputIssue,
      inputsChanged,
      detected,
      resource?.contract?.outputs,
      defaults,
      duplicateFrom,
      disabled,
      handleTestDraft,
      id,
      mode,
      testDisabledReason,
    ],
  );

  return (
    <>
      {duplicateFrom && (
        <AlertMessage type="info" title="Configuration copy">
          Review the script and target references. The Script is created disabled, with its schedule and webhook off.
        </AlertMessage>
      )}
      <FormShell
        mode={mode}
        schema={schema}
        original={original}
        update={update}
        setUpdate={setUpdate}
        onSave={handleSave}
        pending={isPending}
        disabled={disabled}
        saveDisabled={!!duplicateFrom && (duplicateLoading || !duplicate)}
        saveDisabledReason={autoInputs && detected.pending ? detected.hint : undefined}
        preparePreview={({ autoInputs: _mode, inputs, ...fields }) => ({
          ...fields,
          inputs: inputs.map(({ name, type }) => ({ name, type })),
        })}
        saveLabel={duplicateFrom ? 'Review & create' : undefined}
        confirmSave={duplicateFrom ? copyReview.confirmSave : undefined}
        draftKey={duplicateFrom ? undefined : `script:${id ?? 'new'}`}
        draftVersion={metadataChanged ? 2 : 1}
      />
      {copyReview.review}
      {testing && !testDisabledReason && (
        <ScriptInputsDialog
          test
          name={current.name}
          inputs={toContract(current).inputs}
          defaults={JSON.parse(current.defaultArgsJson?.trim() || '{}')}
          submit={handleTestDraft}
          close={() => setTesting(false)}
        />
      )}
    </>
  );
}

function TestDraftButton({ disabledReason, onClick }: { disabledReason?: string; onClick: () => void }) {
  const button = (
    <Button type="button" variant="outline" disabled={disabledReason !== undefined} onClick={onClick}>
      <TestTube2 className="size-3.5" />
      Test Draft
    </Button>
  );

  if (!disabledReason) return button;

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span className="inline-flex">{button}</span>
      </TooltipTrigger>
      <TooltipContent>{disabledReason}</TooltipContent>
    </Tooltip>
  );
}

function toFormValue(script?: AuthorizedScript, defaultTimeoutSeconds?: number): ScriptFormValue {
  if (!script) return emptyScript(defaultTimeoutSeconds);

  return {
    id: script.id,
    name: script.name,
    description: script.description ?? '',
    code: script.code,
    inputs: parameters(script.contract?.inputs, script.analysis),
    defaultArgsJson: script.defaultArgsJson || '{}',
    enabled: script.enabled,
    scheduleEnabled: script.scheduleEnabled,
    scheduleCron: script.scheduleCron ?? '',
    scheduleTimeZone: script.scheduleTimeZone || 'UTC',
    webhook: script.webhook ?? { enabled: false },
    timeoutSeconds: Number(script.timeoutSeconds),
    alertOnFailure: script.alertOnFailure,
    runAsActorId: script.runAsActorId ?? '',
    executor: script.executor,
    tagIds: script.tags?.map((tag) => tag.id) ?? [],
  };
}

function toCreateInput(value: ScriptFormValue): ScriptInput {
  return {
    duplicateSourceId: value.duplicateSourceId,
    name: value.name.trim(),
    description: value.description?.trim() || null,
    code: value.code,
    contract: toContract(value),
    defaultArgsJson: normalizeJsonObject(value.defaultArgsJson),
    enabled: value.enabled,
    scheduleEnabled: value.scheduleEnabled,
    scheduleCron: value.scheduleEnabled || value.duplicateSourceId ? value.scheduleCron?.trim() || null : null,
    scheduleTimeZone:
      value.scheduleEnabled || value.duplicateSourceId ? value.scheduleTimeZone?.trim() || 'UTC' : 'UTC',
    webhook: value.duplicateSourceId ? null : normalizeRunWebhook(value.webhook),
    timeoutSeconds: value.timeoutSeconds == null ? undefined : Number(value.timeoutSeconds),
    alertOnFailure: value.alertOnFailure,
    runAsActorId: value.runAsActorId?.trim() || null,
    executor: value.executor ?? { kind: 'Core' },
    tagIds: value.tagIds ?? [],
  };
}

function toUpdateInput(value: ScriptFormValue, update: Partial<ScriptFormValue>): UpdateScriptInput {
  const input: UpdateScriptInput = {
    code: value.code,
    defaultArgsJson: normalizeJsonObject(value.defaultArgsJson),
    enabled: value.enabled,
    scheduleEnabled: value.scheduleEnabled,
    scheduleTimeZone: value.scheduleTimeZone?.trim() || 'UTC',
    timeoutSeconds: Number(value.timeoutSeconds),
    alertOnFailure: value.alertOnFailure,
    runAsActorId: value.runAsActorId?.trim() || null,
    executor: value.executor ?? { kind: 'Core' },
  };

  if (update.inputs !== undefined) {
    input.contract = toContract(value);
  }

  if (update.scheduleCron !== undefined || update.scheduleEnabled !== undefined) {
    input.scheduleCron = value.scheduleEnabled ? value.scheduleCron?.trim() || null : null;
  }

  if (update.webhook !== undefined) {
    input.webhook = normalizeRunWebhook(value.webhook);
  }

  return input;
}

function normalizeJsonObject(value: unknown) {
  const text = String(value || '{}').trim() || '{}';
  const parsed = JSON.parse(text);
  return JSON.stringify(parsed, null, 2);
}
