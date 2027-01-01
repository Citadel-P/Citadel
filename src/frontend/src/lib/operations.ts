import type { LogEntry } from '@/components/custom/log-viewer';
import { createContext, type ReactNode } from 'react';
import type { ResourceType } from '@/api/types';
import type { TaskSpec } from '@/components/custom/task-sheet';

export type OperationUpdate = {
  id?: string;
  activityId?: string;
  historyLimited?: boolean;
  name?: string;
  platform?: string;
  stage?: string;
  status?: string;
  started?: number;
  finished?: number;
  cancellation?: 'pending' | 'requested' | 'unknown' | 'denied';
  warning?: boolean;
  settled?: boolean;
  error?: string;
};
export const Operations = createContext<{
  inspectWorkflow?: (id: string, minimize?: boolean) => void;
  inspect?: (item: import('@/api/generated/api.types').OperationHistoryItem) => void;
  start: (type: ResourceType, task: TaskSpec) => void;
  track: (
    ...args: [kind: 'build' | 'copy', id: string, ownerId: string] | [kind: 'workflow', id: string, ownerId?: string]
  ) => void;
} | null>(null);

// The original copy dialog can remain mounted outside the operation sheet.
export const CopyCancellations = createContext<
  ReadonlyMap<
    string,
    {
      cancellation: OperationUpdate['cancellation'];
      report: (change: OperationUpdate) => void;
    }
  >
>(new Map());

export type StreamDetails = {
  logs: LogEntry[] | string;
  actions?: ReactNode;
  error?: string;
  warnings?: string[];
  policyFindings?: string[];
  emptyMessage?: string;
};

export const OperationScope = createContext<{
  selected: boolean;
  inspecting?: boolean;
  operationId?: string;
  viewActivity?: () => void;
  renderDetails?: (props: StreamDetails) => ReactNode;
  activityId?: string;
  close: () => void;
  minimize: () => void;
  report: (change: OperationUpdate, detach?: boolean) => void;
  cancellation?: OperationUpdate['cancellation'];
} | null>(null);

export const operationsKey = 'citadel.operations.v1';

export function clearOperations() {
  try {
    sessionStorage.removeItem(operationsKey);
  } catch {
    // Storage may be disabled.
  }
}
