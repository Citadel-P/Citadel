import { useState } from 'react';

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
