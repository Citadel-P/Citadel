import { useEffect, useEffectEvent, useMemo, useState } from 'react';
import { Plus, Trash2, TriangleAlert } from 'lucide-react';
import { parameterError, parameterLimit, type Parameter } from '../contract';
import { ParameterValue } from '@/components/custom/parameter-value';
import { parameterValueError, parameterTypes, initialValue, typeLabel } from '@/lib/parameters';
import { FieldInput, FieldSelect } from '@/components/custom/form-builder';
import { ReferenceSection, ReferenceName } from '@/components/custom/file-binding-review';
import { Button } from '@/components/ui/button';
import { StateBadge } from '@/components/custom/state-badge';

function readDefaults(json?: string | null): Record<string, unknown> | undefined {
  try {
    const value = JSON.parse(json?.trim() || '{}');
    if (value && typeof value === 'object' && !Array.isArray(value)) return value;
  } catch {
    // Keep an incomplete JSON draft intact. Its field owns validation.
  }
}

export type InputSettings = {
  inputs: Parameter[];
  autoInputs: boolean;
  defaultArgsJson?: string | null;
  disabled?: boolean;
  defaultIssue?: string | null;
  onChange: (patch: { inputs: Parameter[]; autoInputs?: boolean } | { defaultArgsJson: string }) => void;
};

export function Parameters({
  inputs,
  autoInputs,
  hints,
  canInfer,
  defaultArgsJson,
  defaultIssue,
  disabled,
  onChange,
  locations,
  goTo,
}: InputSettings & {
  locations: Map<string, number[]>;
  hints?: Record<string, string>;
  canInfer: boolean;
  goTo: (line: number) => void;
}) {
  const [editing, setEditing] = useState<number>();
  const defaults = useMemo(() => readDefaults(defaultArgsJson), [defaultArgsJson]);
  const issue = parameterError(inputs);
  const error = issue ?? defaultIssue;
  const available = [...locations.keys()].filter((name) => !inputs.some((row) => row.name === name));
  const missing = inputs.length > 0 && available.length > 0;
  const overLimit =
    inputs.filter((row) => !row.inferred || locations.has(row.name)).length + available.length > parameterLimit;
  // Source hints can follow edits to the code. A default is only a seed for
  // a new, otherwise untyped input. Editing it must never retype a field.
  function hint(name: string) {
    return hints && Object.hasOwn(hints, name) ? hints[name] : '';
  }
  function initialType(name: string) {
    if (hint(name)) return hint(name);
    if (!defaults || !Object.hasOwn(defaults, name)) return '';
    return parameterTypes.find(({ value }) => !parameterValueError(value, defaults[name]))?.value ?? '';
  }
  function detectedRow(name: string, previous?: Parameter): Parameter {
    const suggested = hint(name);
    // Keep an existing default-based choice stable while editing JSON.
    // Revisit a code-based choice when its type evidence disappears.
    if (!suggested && previous?.inferred === 'default') return previous;
    const type =
      !suggested && previous?.type && Object.hasOwn(defaults ?? {}, name) ? previous.type : initialType(name);
    const inferred = suggested || !type ? 'code' : 'default';
    return previous?.inferred === inferred && previous.type === type ? previous : { name, type, inferred };
  }
  function detectedRows() {
    const rows = inputs.flatMap((row) => {
      if (!row.inferred) return [row];
      if (!locations.has(row.name)) return [];
      return [detectedRow(row.name, row)];
    });
    for (const name of available) rows.push(detectedRow(name));
    return rows;
  }
  const syncInputs = useEffectEvent(() => {
    if (!autoInputs || disabled || !canInfer || !defaults || overLimit) return;
    const next = detectedRows();
    if (next.length !== inputs.length || next.some((row, i) => row !== inputs[i])) onChange({ inputs: next });
  });
  useEffect(() => {
    syncInputs();
  }, [autoInputs, disabled, canInfer, locations, hints, defaults, inputs]);
  const suggestions = inputs.filter(({ name, type }) => {
    const suggested = hint(name);
    return suggested && suggested !== type;
  });
  function add(name: string) {
    onChange({ inputs: [...inputs, { name, type: initialType(name) }] });
  }
  function change(index: number, patch: Partial<Parameter>) {
    onChange({ inputs: inputs.map((row, i) => (i === index ? { name: row.name, type: row.type, ...patch } : row)) });
  }
  function setDefault(name: string, value: unknown) {
    onChange({ defaultArgsJson: JSON.stringify({ ...defaults, [name]: value }, null, 2) });
  }
  return (
    <ReferenceSection
      title="Inputs"
      count={inputs.length + available.length}
      expanded={!!(inputs.length || available.length)}
      summary={
        error ? (
          <StateBadge
            tone="danger"
            indicator={<TriangleAlert />}
            className="ml-auto min-h-5 font-normal"
            value="Check inputs"
          />
        ) : (
          missing && (
            <StateBadge
              tone="warning"
              indicator={<TriangleAlert />}
              className="ml-auto min-h-5 font-normal"
              value={available.length + ' unconfigured'}
            />
          )
        )
      }>
      <div className="max-h-80 divide-y overflow-y-auto border-t">
        {inputs.map(({ name, type }, i) => {
          const lines = locations.get(name) ?? [];
          const hasDefault = defaults && Object.hasOwn(defaults, name);
          const value = hasDefault ? defaults[name] : undefined;
          const valid = !!type && !parameterError([inputs[i]]) && defaults;
          return (
            <div key={i} className="flex flex-wrap items-center gap-2 px-4 py-2">
              {lines.length && editing !== i && inputs.findIndex((row) => row.name === name) === i ? (
                <ReferenceName name={name} lines={lines} goTo={goTo} />
              ) : (
                <div className="w-44 max-w-full" onFocus={() => setEditing(i)} onBlur={() => setEditing(undefined)}>
                  <FieldInput
                    aria-label={`input ${i + 1} name`}
                    placeholder="dryRun"
                    value={name}
                    disabled={disabled}
                    onChange={(name) => change(i, { name })}
                  />
                </div>
              )}
              <div className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2">
                {suggestions.includes(inputs[i]) && (
                  <span className="text-muted-foreground">Suggested {typeLabel(hint(name))}</span>
                )}
                <div className="w-32">
                  <FieldSelect
                    aria-label={`input ${i + 1} type`}
                    value={type}
                    placeholder="Choose type"
                    options={parameterTypes}
                    disabled={disabled}
                    onChange={(type) => change(i, { type })}
                  />
                </div>
                {valid && (
                  <>
                    <div className="w-32">
                      <FieldSelect
                        aria-label={name + ' requirement'}
                        disabled={disabled}
                        value={hasDefault ? 'default' : 'required'}
                        options={[
                          { label: 'Required', value: 'required' },
                          { label: 'Use default', value: 'default' },
                        ]}
                        onChange={(mode) => setDefault(name, mode === 'required' ? undefined : initialValue(type))}
                      />
                    </div>
                    {hasDefault && (
                      <div className="w-44 max-w-full">
                        <ParameterValue
                          name={name + ' default'}
                          type={type}
                          value={value}
                          disabled={disabled}
                          onChange={(v) => setDefault(name, v)}
                          placeholder="Default value"
                        />
                      </div>
                    )}
                  </>
                )}
                <Button
                  aria-label={`Remove input ${i + 1}`}
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  disabled={disabled}
                  onClick={() => onChange({ inputs: inputs.filter((_, n) => n !== i), autoInputs: false })}>
                  <Trash2 className="size-3.5 text-muted-foreground" />
                </Button>
              </div>
            </div>
          );
        })}
        {available.map((name) => (
          <div key={name} className="flex flex-wrap items-center gap-2 px-4 py-2">
            <ReferenceName name={name} lines={locations.get(name)!} goTo={goTo} />
            <div className="ml-auto flex items-center gap-2">
              {defaults && Object.hasOwn(defaults, name) && <span className="text-muted-foreground">Default Args</span>}
              <Button
                type="button"
                variant="outline"
                size="xs"
                disabled={disabled || inputs.length >= parameterLimit}
                onClick={() => add(name)}>
                Configure
              </Button>
            </div>
          </div>
        ))}
      </div>
      <div className="flex flex-wrap items-center gap-2 border-t px-4 py-2">
        {error ? (
          <span role="alert" className="flex items-center gap-1.5 text-status-danger-foreground">
            <TriangleAlert className="size-3.5 shrink-0" /> {error}
          </span>
        ) : (
          <span className={missing ? 'text-status-warning-foreground' : 'text-muted-foreground'}>
            {overLimit
              ? 'Scripts support up to 16 inputs. Choose which names to configure or use free-form JSON.'
              : missing
                ? 'Runs can only supply configured inputs. Configure the remaining names if you need them.'
                : inputs.length
                  ? 'Only use public values.'
                  : 'Use args.name in code. Configuring inputs limits runs to the names you declare.'}
          </span>
        )}
        <div className="ml-auto flex flex-wrap items-center gap-2">
          {suggestions.length > 0 && (
            <Button
              type="button"
              variant="outline"
              size="xs"
              disabled={disabled}
              onClick={() =>
                onChange({
                  inputs: inputs.map((row) =>
                    suggestions.includes(row) ? { name: row.name, type: hint(row.name) } : row,
                  ),
                })
              }>
              Apply suggested types
            </Button>
          )}
          {!autoInputs && available.length > 0 && (
            <Button
              type="button"
              variant="outline"
              size="xs"
              disabled={disabled || !canInfer || overLimit}
              onClick={() => onChange({ inputs: detectedRows(), autoInputs: true })}>
              Use detected inputs
            </Button>
          )}
          {inputs.some((row) => row.inferred) && (
            <Button
              type="button"
              variant="outline"
              size="xs"
              disabled={disabled}
              onClick={() => onChange({ inputs: inputs.filter((row) => !row.inferred), autoInputs: false })}>
              {inputs.every((row) => row.inferred) ? 'Use free-form JSON' : 'Remove detected inputs'}
            </Button>
          )}
          <Button
            type="button"
            variant="outline"
            size="xs"
            disabled={disabled || inputs.length >= parameterLimit}
            onClick={() => add('')}>
            <Plus />
            Add input
          </Button>
        </div>
      </div>
    </ReferenceSection>
  );
}
