import { useState, type ReactNode } from 'react';
import { X } from 'lucide-react';
import { ResourceSelectorField } from '@/components/custom/common';
import { ParameterField, ParameterValue } from '@/components/custom/parameter-value';
import { Button } from '@/components/ui/button';
import { outputReference, upstreamOutputs } from './bindings';
import type { Designer } from './designer';
import { nodeTitle } from './nodes';

export function StepInputs({
  editor,
  defaultLabel = 'Use default',
  empty = null,
}: {
  editor: Designer;
  defaultLabel?: string;
  empty?: ReactNode;
}) {
  const { selected, actions, nodes, graph } = editor;
  const [open, setOpen] = useState<string>();
  const index = actions.indexOf(selected);
  const contract = editor.contracts[index];
  const declared = contract?.inputs ?? {};
  const inputs = graph[index].inputs ?? {};
  const ambiguous = editor.ambiguous.get(selected.id);
  const removed = Object.keys(inputs).filter((name) => !Object.hasOwn(declared, name));
  if (!Object.keys(declared).length && !removed.length) return empty;
  const sources = upstreamOutputs(nodes, graph, index, editor.contracts);
  function change(name: string, value?: unknown) {
    const bindings = { ...selected.bindings };
    const useDefaults = selected.inputMatching?.useDefaults.filter((key) => key !== name);
    if (value === undefined && contract?.defaults?.includes(name)) useDefaults?.push(name);
    if (value === undefined) delete bindings[name];
    else bindings[name] = value;
    editor.update(
      editor.steps.map((s) =>
        s === selected
          ? {
              ...s,
              bindings: Object.keys(bindings).length ? bindings : undefined,
              inputMatching: useDefaults ? { ...s.inputMatching, useDefaults } : undefined,
            }
          : s,
      ),
    );
  }
  return (
    <fieldset className="min-w-0 space-y-3">
      <legend className="font-medium">Inputs</legend>
      <p className="text-xs text-muted-foreground">Values are saved with the workflow. Do not enter secrets.</p>
      {Object.entries(declared).map(([name, type]) => {
        const value = Object.hasOwn(inputs, name) ? inputs[name] : undefined;
        const ref = outputReference(value);
        const automatic = ref && !Object.hasOwn(selected.bindings ?? {}, name);
        const compatible = sources.filter((s) => s.type === type);
        const output = ref && compatible.find((s) => s.id === ref.id && s.field === ref.field);
        // Keep closed pickers small even when many steps expose the same type.
        const options = (open === name ? compatible : output ? [output] : []).map((s) => ({
          id: s.value,
          name: 'Step ' + (s.index + 1) + ' · ' + nodeTitle(nodes[s.index]) + ' · ' + s.field,
          group: 'Step outputs',
        }));
        const defaulted = contract?.defaults?.includes(name);
        const literal =
          type === 'boolean'
            ? [
                { name: 'True', id: 'true' },
                { name: 'False', id: 'false' },
              ]
            : [{ name: 'Enter value', id: 'literal' }];
        let source = 'literal';
        if (ambiguous?.includes(name)) source = '';
        else if (ref) source = output?.value ?? 'missing';
        else if (value === undefined && defaulted) source = 'default';
        else if (type === 'boolean') source = typeof value === 'boolean' ? String(value) : '';
        return (
          <ParameterField key={name} name={name} type={type} action={automatic && 'Auto-linked'}>
            {(defaulted || compatible.length > 0 || ref || type === 'boolean') && (
              <ResourceSelectorField
                aria-label={'Source for ' + name}
                className="min-w-0"
                selected={source}
                placeholder={ambiguous?.includes(name) ? 'Choose a source' : 'Choose a value'}
                searchPlaceholder="Search values and step outputs"
                allowClear={false}
                onOpenChange={(visible) => setOpen(visible ? name : undefined)}
                items={[
                  ...(defaulted ? [{ id: 'default', name: defaultLabel }] : []),
                  ...literal,
                  ...(source === 'missing' ? [{ id: 'missing', name: 'Unavailable · ' + ref?.field }] : []),
                  ...options,
                ]}
                onSelect={(item) => {
                  const choice = item?.id;
                  if (!choice || choice === 'missing' || (choice === source && !automatic)) return;
                  if (choice === 'default') return change(name);
                  if (choice === 'literal') return change(name, type === 'string[]' ? [] : '');
                  if (choice === 'true' || choice === 'false') return change(name, choice === 'true');
                  change(name, choice);
                }}
              />
            )}
            {source === 'literal' && (
              <ParameterValue name={name} type={type} value={value} onChange={(v) => change(name, v)} />
            )}
          </ParameterField>
        );
      })}
      {Object.values(inputs).some(outputReference) && (
        <p className="text-xs text-muted-foreground">This step cannot run if a referenced output is unavailable.</p>
      )}
      {removed.map((name) => (
        <Button key={name} type="button" size="sm" variant="outline" onClick={() => change(name)}>
          <X /> Remove {name}
        </Button>
      ))}
    </fieldset>
  );
}
