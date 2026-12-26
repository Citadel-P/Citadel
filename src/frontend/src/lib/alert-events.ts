import type { AlertEventStatus, AlertEventView } from '@/api/generated/api.types';

const stage = { Active: 0, Acknowledged: 1, Resolved: 2 } satisfies Record<AlertEventStatus, number>;

// A batch of notifications can arrive in either order. The server breaks
// timestamp ties by descending event ID.
export function newestAlertFirst(a: AlertEventView, b: AlertEventView) {
  return Date.parse(b.createdAt) - Date.parse(a.createdAt) || b.id.localeCompare(a.id);
}

// HTTP and realtime can arrive in either order. The same event never reopens.
// Only reconcile rows already present in the caller's authorized selection.
export function latestAlertEvent(current: AlertEventView, incoming?: AlertEventView) {
  return incoming && incoming.id === current.id && stage[incoming.status] >= stage[current.status] ? incoming : current;
}
