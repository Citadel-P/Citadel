import { clsx, type ClassValue } from 'clsx';
import { twMerge } from 'tailwind-merge';
import { truncate } from './truncate';
import * as yaml from 'js-yaml';

export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}

export const getSwarmTaskIdFromContainerName = (name?: string | null) => {
  const normalized = name?.replace(/^\//, '');
  if (!normalized) return undefined;

  return normalized.slice(normalized.lastIndexOf('.') + 1);
};

export function toFixedNumber(
  input: number | undefined | null,
  style?: 'percent',
  digits: number = 2,
): string | undefined {
  if (input === null || input === undefined) {
    return undefined;
  }
  if (input === 0) {
    return style === 'percent' ? '0%' : '0';
  }

  if (style === 'percent') {
    return new Intl.NumberFormat('default', {
      style: 'percent',
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
    }).format(input / 100);
  }

  return input.toFixed(digits);
}

export function getEditedFields(dirtyFields: object | boolean, allValues: object): object {
  if (dirtyFields === true || Array.isArray(dirtyFields)) {
    return allValues;
  }

  return Object.fromEntries(
    Object.keys(dirtyFields).map((key) => [
      key,
      getEditedFields(dirtyFields[key as keyof typeof dirtyFields], allValues[key as keyof typeof allValues]),
    ]),
  );
}

export function formatNumber(value: number): string {
  if (value >= 1_000_000_000) {
    return `${(value / 1_000_000_000).toFixed(1)}B`;
  }
  if (value >= 1_000_000) {
    return `${(value / 1_000_000).toFixed(1)}M`;
  }
  if (value >= 1_000) {
    return `${(value / 1_000).toFixed(1)}k`;
  }
  return value.toString();
}

export function formatId(id?: string): string {
  if (!id) return '';

  const reference = id.slice(id.lastIndexOf('@') + 1);
  const normalized = reference.startsWith('sha256:') ? reference.slice(7) : reference;

  return truncate(normalized, 12, 'right', true);
}

export const filterBySplit = <T>(items: T[] | undefined, search: string, extract: (item: T) => string) => {
  const split = search.toLowerCase().split(' ');
  return (
    (split.length
      ? items?.filter((item) => {
          const target = extract(item).toLowerCase();
          return split.every((term) => target.includes(term));
        })
      : items) ?? []
  );
};
export const normalizeDockerId = (id?: string) => (id ? id.slice(0, 12).toLowerCase() : undefined);

const UUID_PATTERN = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
export const normalizeContainerReference = (id?: string) =>
  id ? (UUID_PATTERN.test(id) ? id.toLowerCase() : normalizeDockerId(id)) : undefined;

export const getTaskName = (task: {
  id: string;
  name?: string | null;
  serviceName?: string | null;
  slot?: number | string | null;
}) => {
  const name = task.name?.trim();
  if (name) return name;

  const serviceName = task.serviceName?.trim();
  return serviceName && task.slot != null ? `${serviceName}.${task.slot}` : `Task ${task.slot ?? task.id.slice(0, 12)}`;
};

export const sortByName = <T extends { name: string; nodeHostname?: string | null }>(items: T[]) =>
  [...items].sort((a, b) => a.name.localeCompare(b.name) || (a.nodeHostname ?? '').localeCompare(b.nodeHostname ?? ''));

export const capitalize = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

export const pluralize = (word: string) => (word.endsWith('y') ? word.slice(0, -1) + 'ies' : word + 's');

export const humanizeResourceLabel = (label: string) =>
  label
    .replace(/^(Registry|Registries)(?=[A-Z]|$)/, 'Container $1')
    .replace(/^GitRepo(?=[A-Z]|$)/, 'GitRepository')
    .replace(/([a-z])([A-Z])/g, '$1 $2');

export const formatActivityEvent = (event: string) => {
  switch (event) {
    case 'AgentUpdate':
      return 'Agent Updated';
    case 'SwarmServiceForceUpdated':
      return 'Swarm Service Tasks Restarted';
    default:
      return humanizeResourceLabel(event);
  }
};

export const formatActivityTitle = ({ eventType, status }: { eventType: string; status: string }) =>
  formatActivityEvent(status === 'Failure' ? eventType.replace(/Completed$/, 'Failed') : eventType);

const environmentNamePattern = /^[A-Za-z_][A-Za-z0-9_]*$/;
// Both workload runtimes match bare keys ignoring case, but substitute
// ${NAME} using the exact binding name. Keep markers and highlights in sync.
export function createEnvironmentParser(names: string[], resourceLabel: string, lookupReady: boolean) {
  const byName = new Map(names.map((name) => [name.toLowerCase(), name]));
  const known = new Set(names);

  return (line: string) => {
    const separator = line.indexOf('=');
    const key = (separator < 0 ? line : line.slice(0, separator)).trim();
    const references: { name: string; startColumn: number; length: number }[] = [];
    if (!environmentNamePattern.test(key)) {
      return { key, references, error: 'Enter a valid environment key.' };
    }
    if (separator < 0) {
      references.push({
        name: byName.get(key.toLowerCase()) ?? key,
        startColumn: line.indexOf(key) + 1,
        length: key.length,
      });
    } else {
      for (const match of line.matchAll(/(?<!\$)\$\{([^}]*)(?:\}|$)/g)) {
        if (!match[0].endsWith('}') || !environmentNamePattern.test(match[1])) {
          return { key, references, error: 'Use `${NAME}` for a binding reference.' };
        }
        references.push({ name: match[1], startColumn: match.index + 1, length: match[0].length });
      }
    }
    const missing = lookupReady && references.find(({ name }) => !known.has(name));
    const error = missing ? `${missing.name} is missing from ${resourceLabel} and global Bindings.` : null;
    return { key, references, error };
  };
}

export const serializeData = (data: unknown, format: 'json' | 'yaml' = 'yaml') => {
  try {
    if (format === 'yaml') {
      return yaml.dump(data, { noRefs: true });
    }
    return JSON.stringify(data, null, 2);
  } catch {
    return format === 'yaml' ? '# Error serializing YAML' : '// Error serializing JSON';
  }
};

export const isUnmanagedContainer = (container: {
  isSystem?: boolean;
  isSwarmTask?: boolean;
  hasCitadelOwnershipLabels?: boolean;
  deploymentId?: string | null;
  stackId?: string | null;
}) => container.isSystem !== true && container.isSwarmTask !== true && !container.deploymentId && !container.stackId;

/** Web Crypto UUIDs also work on HTTP LAN origins without randomUUID. */
export function randomUuid(): string {
  if (typeof crypto.randomUUID === 'function') return crypto.randomUUID();
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}
