import { useEffect, useEffectEvent, useMemo, useRef, useState } from 'react';
import { Plus, Trash2, TriangleAlert } from 'lucide-react';
import { isDraftInput, parameterError, parameterLimit, type Parameter } from '../contract';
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

type InputPatch = { inputs?: Parameter[]; autoInputs?: boolean; defaultArgsJson?: string };

export type InputSettings = {
  inputs: Parameter[];
  autoInputs: boolean;
  defaultArgsJson?: string | null;
  disabled?: boolean;
  defaultIssue?: string | null;
  onChange: (patch: InputPatch) => void;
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
  // Monaco undo restores text only. Keep removed settings in memory for
  // this edit session, outside the active contract and persisted draft.
  const removed = useRef(new Map<string, { row: Parameter; index: number; value: unknown }>());
  const previousJson = useRef<string | null | undefined>(undefined);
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
    if (previous?.inferred === 'saved') {
      return suggested && suggested !== previous.type ? { ...previous, type: suggested } : previous;
    }
    // Keep an existing default-based choice stable while editing JSON.
    // Revisit a code-based choice when its type evidence disappears.
    if (!suggested && previous?.inferred === 'default') return previous;
    const type =
      !suggested && previous?.type && Object.hasOwn(defaults ?? {}, name) ? previous.type : initialType(name);
    const inferred = suggested || !type ? 'code' : 'default';
    return previous?.inferred === inferred && previous.type === type ? previous : { name, type, inferred };
  }
  function sync(force = false) {
    if (disabled || !canInfer || overLimit) return;
    if (!force && !autoInputs && !removed.current.size && !inputs.some(isDraftInput)) return;
    const nextDefaults = { ...defaults };
    const next = inputs.flatMap((row, index) => {
      if (!row.inferred) return [row];
      if (locations.has(row.name)) return [detectedRow(row.name, row)];
      if (row.inferred === 'saved' && !autoInputs && !force) return [row];
      removed.current.set(row.name, { row, index, value: defaults?.[row.name] });
      delete nextDefaults[row.name];
      return [];
    });
    // Restore in declaration order even when the code references them in a different order.
    const returning = [...removed.current.values()].filter(({ row }) => available.includes(row.name));
    for (const { row, index, value } of returning.sort((a, b) => a.index - b.index)) {
      next.splice(index, 0, detectedRow(row.name, row));
      if (value !== undefined && !Object.hasOwn(nextDefaults, row.name)) nextDefaults[row.name] = value;
      removed.current.delete(row.name);
    }
    if (autoInputs || force) {
      for (const name of available) {
        if (!next.some((row) => row.name === name)) next.push(detectedRow(name));
      }
    }
    while (removed.current.size > parameterLimit) removed.current.delete(removed.current.keys().next().value!);
    if (!force && next.length === inputs.length && next.every((row, i) => row === inputs[i])) return;
    const patch: InputPatch = { inputs: next };
    if (force) patch.autoInputs = true;
    if (defaults && JSON.stringify(nextDefaults) !== JSON.stringify(defaults)) {
      const previous = readDefaults(previousJson.current);
      patch.defaultArgsJson =
        previous &&
        previousJson.current &&
        Object.keys(previous).length === Object.keys(nextDefaults).length &&
        Object.keys(previous).every((key) => JSON.stringify(previous[key]) === JSON.stringify(nextDefaults[key]))
          ? previousJson.current
          : JSON.stringify(nextDefaults, null, 2);
      previousJson.current = defaultArgsJson;
    }
    onChange(patch);
  }
  const syncInputs = useEffectEvent(() => sync());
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
  function removeInputs(selection: number | 'detected') {
    const next = inputs.filter((row, i) => (selection === 'detected' ? !isDraftInput(row) : i !== selection));
    const patch: InputPatch = { inputs: next };
    if (selection === 'detected' || locations.has(inputs[selection].name)) {
      patch.autoInputs = false;
      removed.current.clear();
      previousJson.current = undefined;
    }
    // Switching to free-form JSON keeps the values. Deleting a declaration
    // removes its default unless another row still owns it.
    if (defaults && (selection !== 'detected' || next.length)) {
      const remaining = { ...defaults };
      for (const { name } of inputs) {
        if (!next.some((row) => row.name === name)) delete remaining[name];
      }
      if (Object.keys(remaining).length !== Object.keys(defaults).length)
        patch.defaultArgsJson = JSON.stringify(remaining, null, 2);
    }
    onChange(patch);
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
              {name && !lines.length && canInfer && !isDraftInput(inputs[i]) && (
                <StateBadge tone="neutral" value="Unused" />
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
                  onClick={() => removeInputs(i)}>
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
              onClick={() => sync(true)}>
              Use detected inputs
            </Button>
          )}
          {inputs.some(isDraftInput) && (
            <Button
              type="button"
              variant="outline"
              size="xs"
              disabled={disabled}
              onClick={() => removeInputs('detected')}>
              {inputs.every(isDraftInput) ? 'Use free-form JSON' : 'Remove detected inputs'}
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
