import { useState } from 'react';
import { BackupRepositoryStatus, type BackupRepositoryView } from '@/api/generated/api.types';
import type { BackupRepositoryFormInput } from '../input';

export function useBackupRepositoryDraft(repository?: BackupRepositoryView | null) {
  const [draft, setDraft] = useState<Partial<BackupRepositoryFormInput>>({});
  const ready = repository?.status === BackupRepositoryStatus.Ready;
  // A later validation failure must not bring back edits from before the lock.
  if (ready && draft.spec) {
    setDraft(draft.name === undefined ? {} : { name: draft.name });
  }
  return { draft, setDraft, ready };
}
