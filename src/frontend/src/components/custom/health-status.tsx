import { EmptyValue } from '@/features/tags/components';
import { useEffect, useState } from 'react';
import { Activity, HeartCrack } from 'lucide-react';
import { ContainerHealthStatus as Status, type ContainerHealthView } from '@/api/generated/api.types';
import { cn } from '@/lib/utils';
import { StateBadge } from './state-badge';
import { statusIconClass, type StatusTone } from './status-tone';

export const healthLabels: Record<Status | 'Partial', string> = {
  Partial: 'Partial health',
  Healthy: 'Healthy',
  Unhealthy: 'Unhealthy',
  Starting: 'Starting',
  NoCheck: 'No check',
  Disabled: 'Disabled',
  NotRunning: 'Not running',
  Unknown: 'Unknown',
};
export type HealthContainer = {
  health?: ContainerHealthView | null;
  state?: string;
  projectionStaleSince?: number | null;
};
export function inactiveHealthCheckMessage(status: `${Status}`): string | undefined {
  if (status === Status.NoCheck) return 'No health check configured for this container.';
  if (status === Status.Disabled) return 'Health checks are disabled for this container.';
}
export function isHealthObservationFresh(observedAt: number | null | undefined, now: number) {
  return !!observedAt && now >= observedAt && now - observedAt <= 180_000;
}
export function currentHealth(container: HealthContainer, now = Date.now()): Status {
  if (container.projectionStaleSince || container.state === 'Offline') return Status.Unknown;
  if (['Created', 'Exited', 'Dead', 'Paused', 'Restarting', 'Removing'].includes(container.state ?? ''))
    return Status.NotRunning;
  const health = container.health;
  if (!health || !isHealthObservationFresh(health.observedAt, now)) return Status.Unknown;
  return health.status;
}
export function useHealthClock() {
  const [, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  }, []);
  // A newly received snapshot can be newer than the last timer tick.
  // This timer-driven display samples wall time on render so a new observation is not mistaken for a future timestamp.
  // eslint-disable-next-line react-hooks/purity
  return Date.now();
}
/** Status tone for a health state; Partial and stale observations read as unknown. */
export function healthStatusTone(status: `${Status}` | 'Partial'): StatusTone {
  if (status === Status.Healthy) return 'success';
  if (status === Status.Unhealthy) return 'danger';
  if (status === Status.Starting) return 'queued';
  if (status === Status.Unknown || status === 'Partial') return 'unknown';
  return 'neutral';
}
/** Icon color for a health state. */
export function healthTone(status: `${Status}` | 'Partial') {
  return statusIconClass[healthStatusTone(status)];
}
export function HealthIcon({ status, className }: { status: `${Status}` | 'Partial'; className?: string }) {
  const Icon = status === Status.Unhealthy ? HeartCrack : Activity;
  return <Icon className={cn('size-4', healthTone(status), className)} aria-hidden="true" />;
}
export function healthPlaceholder(status: `${Status}` | 'Partial', label = healthLabels[status]) {
  return healthStatusTone(status) === 'neutral' ? (
    <span className="inline-flex">
      <EmptyValue centered title={label} />
      <span className="sr-only">{label}</span>
    </span>
  ) : undefined;
}
export function HealthLabel({ status }: { status: `${Status}` | 'Partial' }) {
  return (
    <StateBadge
      value={status}
      kind="health"
      label={healthLabels[status]}
      indicator={status === Status.Unhealthy ? <HeartCrack aria-hidden="true" /> : <Activity aria-hidden="true" />}
    />
  );
}
export const healthTime = (value?: string | number | null) =>
  value ? new Date(value).toLocaleString() : 'Not observed';

export const healthOrder: (Status | 'Partial')[] = [
  Status.Unhealthy,
  Status.Unknown,
  'Partial',
  Status.Starting,
  Status.Healthy,
  Status.NotRunning,
  Status.Disabled,
  Status.NoCheck,
];
