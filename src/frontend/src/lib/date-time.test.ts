import { UserDateTimeFormat } from '@/api/generated/api.types';
import { formatDateTime, parseCitadelDate } from './date-time';

it('treats the API year 1 value as a time that was never recorded', () => {
  expect(parseCitadelDate('0001-01-01T00:00:00Z')).toBeNull();
  expect(formatDateTime('0001-01-01T00:00:00Z', 'UTC', UserDateTimeFormat.System)).toBe('-');
  expect(parseCitadelDate('2026-12-01T10:00:00Z')?.getUTCFullYear()).toBe(2026);
});
