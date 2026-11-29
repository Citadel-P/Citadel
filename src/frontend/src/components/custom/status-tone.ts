/**
 * Status tones are the shared visual language for resource, run and health states.
 * Map a state to a tone in status-resolver.ts, then render it
 * with StateIndicator, StateBadge or these classes so every resource shows the same
 * meaning the same way.
 * Token values live in main.css (`--status-<tone>*`).
 *
 * Rules:
 * - A long-lived resource that is running or healthy is `success`; a run, job or
 *   operation that is in progress is `info`.
 * - Waiting or transitioning states are `queued` for dots, badges and icons alike.
 * - A missing or stale observation is always `unknown` (gray).
 * - `special` (violet) is only for states outside the health scale, such as
 *   restricted visibility.
 * - Dots and icons use the indicator color; text and badges use the foreground color.
 */
export type StatusTone =
  /** Running or healthy resource, succeeded run, ready. */
  | 'success'
  /** Run, job or operation in progress; informational. */
  | 'info'
  /** Waiting or transitioning: queued, pending, applying, restarting, starting. */
  | 'queued'
  /** Needs attention: degraded, paused, finished with warnings. */
  | 'warning'
  /** Failed, dead, offline or unreachable. */
  | 'danger'
  /** Exists but has not started yet: created, uninitialized, not started. */
  | 'idle'
  /** Deliberately inactive: stopped, cancelled, disabled. */
  | 'neutral'
  /** No current observation. */
  | 'unknown'
  /** A state outside the health scale, such as restricted visibility. */
  | 'special';

/** Solid fill for status dots and small indicators. */
export const statusIndicatorClass: Record<StatusTone, string> = {
  success: 'bg-status-success',
  info: 'bg-status-info',
  queued: 'bg-status-queued',
  warning: 'bg-status-warning',
  danger: 'bg-status-danger',
  idle: 'bg-status-idle',
  neutral: 'bg-status-neutral',
  unknown: 'bg-status-unknown',
  special: 'bg-status-special',
};

/** Text color for status icons, matching the indicator fill. */
export const statusIconClass: Record<StatusTone, string> = {
  success: 'text-status-success',
  info: 'text-status-info',
  queued: 'text-status-queued',
  warning: 'text-status-warning',
  danger: 'text-status-danger',
  idle: 'text-status-idle',
  neutral: 'text-status-neutral',
  unknown: 'text-status-unknown',
  special: 'text-status-special',
};

/** Tinted border, background and readable text for status badges. */
export const statusBadgeClass: Record<StatusTone, string> = {
  success: 'border-status-success-border bg-status-success-subtle text-status-success-foreground',
  info: 'border-status-info-border bg-status-info-subtle text-status-info-foreground',
  queued: 'border-status-queued-border bg-status-queued-subtle text-status-queued-foreground',
  warning: 'border-status-warning-border bg-status-warning-subtle text-status-warning-foreground',
  danger: 'border-status-danger-border bg-status-danger-subtle text-status-danger-foreground',
  idle: 'border-status-idle-border bg-status-idle-subtle text-status-idle-foreground',
  neutral: 'border-status-neutral-border bg-status-neutral-subtle text-status-neutral-foreground',
  unknown: 'border-status-unknown-border bg-status-unknown-subtle text-status-unknown-foreground',
  special: 'border-status-special-border bg-status-special-subtle text-status-special-foreground',
};

/** Readable text color for inline status text and alerts. */
export const statusTextClass: Record<StatusTone, string> = {
  success: 'text-status-success-foreground',
  info: 'text-status-info-foreground',
  queued: 'text-status-queued-foreground',
  warning: 'text-status-warning-foreground',
  danger: 'text-status-danger-foreground',
  idle: 'text-status-idle-foreground',
  neutral: 'text-status-neutral-foreground',
  unknown: 'text-status-unknown-foreground',
  special: 'text-status-special-foreground',
};
