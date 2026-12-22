import { Plus, SlidersHorizontal, Trash2 } from 'lucide-react';
import { bindingSourceIcon } from '@/lib/icons';
import { savedSecretOptions } from '@/lib/resource-binding-input';
import { BuildArgSpec, BuildSecretSpec, SecretDefinitionView } from '@/api/generated/api.types';
import {
  formEditorClass,
  FieldNumber,
  FieldInput,
  FieldSelect,
  FieldSwitch,
  defineField,
  defineGroupField,
  defineRowField,
  defineSection,
} from '@/components/custom/form-builder';
import { MonacoEditor, type MonacoDiagnostic } from '@/lib/monaco';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { useMemo, useState } from 'react';
import type { BuildInput } from './form';

const buildKitSecretIdPattern = /^[A-Za-z0-9._-]+$/;

const JsonArrayEditor = <T,>({
  value,
  filename,
  helperText,
  onChange,
}: {
  value: T[];
  filename: string;
  helperText: string;
  onChange: (value: T[]) => void;
}) => {
  const [raw, setRaw] = useState(() => formatJson(value));
  const [diagnostics, setDiagnostics] = useState<MonacoDiagnostic[]>([]);

  return (
    <div className="flex flex-col gap-2">
      <MonacoEditor
        className={formEditorClass}
        language="json"
        filename={filename}
        value={raw}
        minHeight={180}
        diagnostics={diagnostics}
        onValueChange={(next) => {
          setRaw(next);
          const result = parseJsonArrayWithDiagnostics<T>(next);
          setDiagnostics(result.diagnostics);
          if (result.value) onChange(result.value);
        }}
      />
      <p className="text-xs text-muted-foreground">{helperText}</p>
    </div>
  );
};

const BuildSecretsField = ({
  value,
  secrets,
  isLoading,
  disabled,
  onChange,
}: {
  value?: BuildSecretSpec[] | null;
  secrets: SecretDefinitionView[];
  isLoading?: boolean;
  disabled?: boolean;
  onChange: (value: BuildSecretSpec[]) => void;
}) => {
  const buildSecrets = value ?? [];
  const secretOptions = useMemo(
    () =>
      savedSecretOptions(secrets, 'Build').map(({ id, name, source }) => {
        const Icon = bindingSourceIcon(source);
        return {
          value: id,
          label: Icon ? (
            <span className="inline-flex items-center gap-2">
              <Icon aria-hidden className="size-4 shrink-0" />
              {name}
            </span>
          ) : (
            name
          ),
        };
      }),
    [secrets],
  );

  const setSecret = (index: number, patch: Partial<BuildSecretSpec>) => {
    onChange(
      buildSecrets.map((secret, currentIndex) =>
        currentIndex === index
          ? {
              ...secret,
              ...patch,
            }
          : secret,
      ),
    );
  };

  const removeSecret = (index: number) => {
    onChange(buildSecrets.filter((_, currentIndex) => currentIndex !== index));
  };

  return (
    <div className="flex flex-col gap-3">
      {buildSecrets.length === 0 ? (
        <p className="text-xs text-muted-foreground">
          Add secrets only when your Dockerfile uses BuildKit secret mounts such as{' '}
          <span className="font-mono">RUN --mount=type=secret,id=npmrc</span>.
        </p>
      ) : null}

      {buildSecrets.map((secret, index) => {
        const hasSecretSelection = secretOptions.some((option) => option.value === secret.secretId);
        return (
          <div
            key={`build-secret-${index}`}
            className="grid gap-3 border-b pb-3 last:border-b-0 @2xl/form:grid-cols-[minmax(0,1fr)_minmax(0,1.4fr)_auto]">
            <div className="flex min-w-0 flex-col gap-1">
              <span className="text-xs font-medium text-muted-foreground">BuildKit ID</span>
              <FieldInput
                aria-label={`BuildKit ID ${index + 1}`}
                value={secret.id}
                disabled={disabled}
                onChange={(id) => setSecret(index, { id })}
                placeholder="e.g. npmrc"
                className="w-full max-w-full"
              />
              {secret.id && !buildKitSecretIdPattern.test(secret.id) ? (
                <p className="text-xs text-destructive">Use letters, numbers, dot, underscore, or dash.</p>
              ) : (
                <p className="text-xs text-muted-foreground">This must match the id used in the Dockerfile.</p>
              )}
            </div>
            <div className="flex min-w-0 flex-col gap-1">
              <span className="text-xs font-medium text-muted-foreground">Citadel Secret</span>
              {disabled ? (
                <Input
                  aria-label={`Citadel Secret ${index + 1}`}
                  value={secret.secretId}
                  disabled
                  className="w-full max-w-full h-(--control-height)"
                />
              ) : (
                <FieldSelect
                  aria-label={`Citadel Secret ${index + 1}`}
                  value={hasSecretSelection ? secret.secretId : undefined}
                  options={secretOptions}
                  disabled={disabled || isLoading || secretOptions.length === 0}
                  placeholder={isLoading ? 'Loading secrets...' : 'Select secret'}
                  onChange={(secretId) => setSecret(index, { secretId })}
                  className="w-full max-w-full"
                />
              )}
              {!disabled && !isLoading && secretOptions.length === 0 ? (
                <p className="text-xs text-status-warning-foreground">
                  Create a Citadel secret before adding build secrets.
                </p>
              ) : !disabled && secret.secretId && !hasSecretSelection ? (
                <p className="text-xs text-status-warning-foreground">Selected secret is no longer available.</p>
              ) : (
                <p className="text-xs text-muted-foreground">Secret value is resolved only when the run starts.</p>
              )}
            </div>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              className="justify-self-end text-muted-foreground hover:text-destructive @2xl/form:mt-5"
              disabled={disabled}
              onClick={() => removeSecret(index)}
              title="Remove build secret">
              <Trash2 className="size-4" />
            </Button>
          </div>
        );
      })}

      <Button
        type="button"
        variant="outline"
        className="w-fit"
        disabled={disabled}
        onClick={() =>
          onChange([
            ...buildSecrets,
            {
              id: '',
              secretId: '',
            },
          ])
        }>
        <Plus className="size-4" />
        Add Build Secret
      </Button>
    </div>
  );
};

function formatJson(value: unknown) {
  try {
    return JSON.stringify(value ?? [], null, 2);
  } catch {
    return '[]';
  }
}

function parseJsonArrayWithDiagnostics<T>(value: string): { value?: T[]; diagnostics: MonacoDiagnostic[] } {
  try {
    const parsed = JSON.parse(value || '[]');
    if (!Array.isArray(parsed)) {
      return {
        diagnostics: [
          {
            lineNumber: 1,
            startColumn: 1,
            message: 'Value must be a JSON array.',
          },
        ],
      };
    }

    return { value: parsed as T[], diagnostics: [] };
  } catch (error) {
    return {
      diagnostics: [
        {
          lineNumber: 1,
          startColumn: 1,
          message: error instanceof Error ? error.message : 'Invalid JSON.',
        },
      ],
    };
  }
}

function validateJsonArray(value: unknown) {
  return Array.isArray(value) ? null : 'Must be a JSON array';
}

function validateBuildSecrets(value: unknown, secrets: SecretDefinitionView[], isLoadingSecrets: boolean) {
  if (!Array.isArray(value)) return 'Build secrets must be a list.';

  const usedIds = new Set<string>();
  for (const entry of value as BuildSecretSpec[]) {
    const id = entry.id?.trim();
    if (!id) return 'BuildKit secret id is required.';
    if (!buildKitSecretIdPattern.test(id)) return `BuildKit secret id "${id}" is invalid.`;
    const normalizedId = id.toLowerCase();
    if (usedIds.has(normalizedId)) return `BuildKit secret id "${id}" is mapped more than once.`;
    usedIds.add(normalizedId);

    if (!entry.secretId) return `Select a Citadel secret for "${id}".`;
    if (!isLoadingSecrets && !secrets.some((secret) => secret.id === entry.secretId)) {
      return `Citadel secret for "${id}" is no longer available.`;
    }
  }

  return null;
}

export function buildOptionsSection({
  disabled,
  duplicateFrom,
  secrets,
  isLoadingSecrets,
}: {
  disabled?: boolean;
  duplicateFrom: string | null;
  secrets: SecretDefinitionView[];
  isLoadingSecrets: boolean;
}) {
  return defineSection<BuildInput>({
    title: 'Build',
    items: [
      defineGroupField<BuildInput>({
        id: 'options',
        navigation: { icon: SlidersHorizontal },
        label: 'Options',
        items: [
          defineField({
            key: 'enabled',
            label: 'Enabled',
            description: 'Disabled builds cannot be queued manually or by future webhook automation.',
            render: (value, set) => (
              <FieldSwitch
                disabled={!!duplicateFrom}
                id="build-enabled"
                checked={value !== false}
                onChange={(enabled) => set({ enabled })}
              />
            ),
          }),
          defineRowField<BuildInput>({
            id: 'limits',
            fields: [
              defineField({
                key: 'timeoutSeconds',
                label: 'Timeout',
                validate: (value) =>
                  Number.isInteger(value) && value >= 60 && value <= 86400
                    ? null
                    : 'Use a whole number between 60 and 86,400 seconds.',
                description: 'Maximum time Docker may spend building and pushing before the run is timed out.',
                required: true,
                render: (value, set) => (
                  <FieldNumber
                    unit="s"
                    min={60}
                    max={86400}
                    value={value}
                    onChange={(v) => set({ timeoutSeconds: v })}
                  />
                ),
              }),
              defineField({
                key: 'retentionRunCount',
                label: 'Run retention',
                validate: (value) =>
                  Number.isInteger(value) && value >= 1 && value <= 1000
                    ? null
                    : 'Use a whole number between 1 and 1,000.',
                description: 'Number of recent run records to keep for this build project.',
                required: true,
                render: (value, set) => (
                  <FieldNumber
                    stepper
                    min={1}
                    max={1000}
                    value={value}
                    onChange={(v) => set({ retentionRunCount: v })}
                  />
                ),
              }),
            ],
          }),
          defineField({
            key: 'buildArgs',
            label: 'Build arguments',
            description: 'JSON array of build args, for example [{"name":"NODE_ENV","value":"production"}].',
            validate: validateJsonArray,
            render: (value, set) => (
              <JsonArrayEditor<BuildArgSpec>
                value={value ?? []}
                filename="build-arguments.json"
                helperText="Each item becomes a Docker build arg. Do not put secrets here; Docker can expose build args in image metadata."
                onChange={(buildArgs) => set({ buildArgs })}
              />
            ),
          }),
          defineField({
            key: 'buildSecrets',
            label: 'Build secrets',
            description:
              'Map BuildKit secret ids to existing Citadel secrets. Do not put raw secret values in build arguments.',
            validate: (value) => (disabled ? null : validateBuildSecrets(value, secrets, isLoadingSecrets)),
            render: (value, set) => (
              <BuildSecretsField
                value={value ?? []}
                secrets={secrets}
                isLoading={isLoadingSecrets}
                disabled={disabled}
                onChange={(buildSecrets) => set({ buildSecrets })}
              />
            ),
          }),
        ],
      }),
    ],
  });
}
