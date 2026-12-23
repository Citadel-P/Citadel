import { UserDateTimeFormat } from '@/api/generated/api.types';

export type DateTimeFormatter = (value: unknown, mode?: 'exact') => string;

const ISO_WITHOUT_OFFSET = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?$/;

export function getBrowserTimezone() {
  return Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';
}

export function parseCitadelDate(value: unknown): Date | null {
  if (!value) return null;
  if (value instanceof Date) return Number.isNaN(value.getTime()) ? null : value;

  const dateValue =
    typeof value === 'string' && ISO_WITHOUT_OFFSET.test(value)
      ? new Date(`${value}Z`)
      : new Date(value as string | number);

  // The API reports year 1 for a time that was never recorded.
  return Number.isNaN(dateValue.getTime()) || dateValue.getUTCFullYear() <= 1 ? null : dateValue;
}

export function formatDateTime(
  value: unknown,
  timeZone: string | null | undefined,
  format: UserDateTimeFormat | undefined,
) {
  const date = parseCitadelDate(value);
  if (!date) return '-';

  const hour12 =
    format === UserDateTimeFormat.TwelveHour ? true : format === UserDateTimeFormat.TwentyFourHour ? false : undefined;

  const options: Intl.DateTimeFormatOptions = {
    dateStyle: 'medium',
    timeStyle: 'short',
    timeZone: timeZone || getBrowserTimezone(),
    hour12,
  };

  try {
    return new Intl.DateTimeFormat(undefined, options).format(date);
  } catch {
    return new Intl.DateTimeFormat(undefined, { ...options, timeZone: 'UTC' }).format(date);
  }
}

export function formatRunDuration(ms: number) {
  const seconds = ms / 1000;
  if (seconds < 60) return `${Number(seconds.toFixed(1))}s`;
  const minutes = Math.floor(seconds / 60);
  return `${minutes}m ${Math.floor(seconds % 60)}s`;
}
