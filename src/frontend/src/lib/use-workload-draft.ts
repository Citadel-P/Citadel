import { useState } from 'react';
import type { ConfigFile, StackFileView } from '@/api/generated/api.types';

// Compare in mount order, independently of the property order returned by the API.
export function sameWorkloadFiles<T extends ConfigFile | StackFileView>(files: T[], saved: T[]) {
  return (
    files.length === saved.length &&
    files.every((file, index) => {
      const original = saved[index];
      return (
        file.path === original.path &&
        file.revision === original.revision &&
        file.content === original.content &&
        ('target' in file
          ? 'target' in original && file.target === original.target
          : 'kind' in original && file.kind === original.kind && file.project === original.project) &&
        JSON.stringify(file.bindings) === JSON.stringify(original.bindings)
      );
    })
  );
}

// A missing list and an empty list both mean no files. Keep [] when it deletes saved files.
export function omitUnchangedConfigFiles<T extends { spec?: { configFiles?: ConfigFile[] | null } }>(
  update: T,
  saved?: ConfigFile[] | null,
): T {
  if (!update.spec?.configFiles || !sameWorkloadFiles(update.spec.configFiles, saved ?? [])) return update;
  const { spec, ...rest } = update;
  const { configFiles: _files, ...other } = spec;
  return (Object.keys(other).length ? { ...rest, spec: other } : rest) as T;
}

// Keep the original and its concurrency token together across realtime refreshes.
export function useWorkloadDraft<T extends { rowVersion?: number | string }>(
  id: string | undefined,
  latest: T,
  dirty: boolean,
) {
  const [base, setBase] = useState<{ id: string; value: T }>();
  const editing = dirty && id && latest.rowVersion != null;
  if (editing && base?.id !== id) setBase({ id, value: latest });
  if (!editing && base) setBase(undefined);
  const original = editing && base?.id === id ? base.value : latest;
  return { original, stale: original.rowVersion !== latest.rowVersion };
}
