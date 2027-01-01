import type { ScriptAnalysis, ScriptInputContract } from '@/api/generated/api.types';
import { parameterTypes, parameterValueError } from '@/lib/parameters';

export const parameterLimit = 16;
const bytes = new TextEncoder();
const reserved = ['constructor', 'prototype'];

// Keep editable rows in FormBuilder so incomplete or duplicate names survive
// draft restore and cannot overwrite a neighboring field before validation.
export type Parameter = { name: string; type: string; inferred?: 'code' | 'default' | 'saved' };
export function isDraftInput(row: Parameter) {
  return row.inferred === 'code' || row.inferred === 'default';
}

export function parameters(map?: Record<string, string>, analysis?: ScriptAnalysis | null): Parameter[] {
  // The saved contract has no origin flag. Only follow the code when its
  // complete analysis accounts for both the declared name and type.
  return Object.entries(map ?? {}).map(([name, type]) =>
    analysis && !analysis.truncated && analysis.inferredInputs?.[name] === type
      ? { name, type, inferred: 'saved' }
      : { name, type },
  );
}

export function toContract({ inputs }: { inputs: Parameter[] }): ScriptInputContract {
  return { inputs: Object.fromEntries(inputs.map(({ name, type }) => [name, type])) };
}

export function parameterError(rows: Parameter[]) {
  if (rows.length > parameterLimit) return `Declare up to ${parameterLimit} inputs.`;
  const used = new Set<string>();
  for (const { name, type } of rows) {
    if (!/^[a-zA-Z][a-zA-Z0-9_]{0,63}$/.test(name))
      return 'Start each name with a letter and use up to 64 letters, digits or underscores.';
    const key = name.toLowerCase().replaceAll('_', '');
    if (reserved.includes(key)) return `“${name}” is reserved. Choose another name.`;
    if (
      key === 'pat' ||
      /password|passwd|passphrase|secret|token|credential|apikey|privatekey|accesskey|authorization/.test(key)
    )
      return 'These values are public. Use non-sensitive names and values.';
    if (used.has(name)) return `“${name}” is already used by another input.`;
    if (!parameterTypes.some((option) => option.value === type)) return `Choose a type for “${name}”.`;
    used.add(name);
  }
  return null;
}

export function argsTooLarge(args: object, pretty = false) {
  try {
    return bytes.encode(JSON.stringify(args, null, pretty ? 2 : 0)).length > 65536;
  } catch {
    return true;
  }
}

export function defaultsError(value: string | null | undefined, inputs: Parameter[], scheduled: boolean) {
  let parsed: unknown;
  try {
    parsed = JSON.parse(value?.trim() || '{}');
  } catch {
    return 'Default args must be valid JSON.';
  }
  if (!parsed || Array.isArray(parsed) || typeof parsed !== 'object') return 'Default args must be a JSON object.';
  if (argsTooLarge(parsed, true)) return 'Default args cannot exceed 64 KiB.';
  if (!inputs.length) return null;
  for (const [name, argument] of Object.entries(parsed)) {
    const input = inputs.find((row) => row.name === name);
    if (!input) return `Declare “${name}” as an input or remove it from Default Args.`;
    const issue = parameterValueError(input.type, argument);
    if (issue) return `“${name}” · ${issue}`;
  }
  const missing = inputs.find(({ name }) => name && !Object.hasOwn(parsed, name));
  return scheduled && missing ? `Scheduled runs need a default for “${missing.name}”.` : null;
}
