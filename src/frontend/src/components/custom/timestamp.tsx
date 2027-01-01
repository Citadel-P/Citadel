import { useEffect, useState } from 'react';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { EmptyValue } from '@/features/tags/components';
import { type DateTimeFormatter, formatRunDuration, parseCitadelDate } from '@/lib/date-time';
import { cn } from '@/lib/utils';

export function Timestamp({
  value,
  formatDateTime,
  className,
}: {
  value: unknown;
  formatDateTime: DateTimeFormatter;
  className?: string;
}) {
  const absolute = formatDateTime(value, 'exact');
  const displayed = formatDateTime(value);
  const date = parseCitadelDate(value);

  if (!date) return <EmptyValue className={cn('text-sm', className)} />;

  return (
    <time
      dateTime={date.toISOString()}
      title={absolute}
      aria-label={absolute}
      className={cn('inline-block max-w-44 truncate align-bottom text-left text-sm text-foreground', className)}>
      {displayed}
    </time>
  );
}

// Mount inside hover content so closed cards don't subscribe to profile changes.
export function ProfileTimestamp({ value, className }: { value: unknown; className?: string }) {
  const formatDateTime = useProfileDateTimeFormatter();
  return <Timestamp value={value} className={className} formatDateTime={formatDateTime} />;
}

export function Elapsed({ start, end }: { start: string | number; end?: string | number | null }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (end != null) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [end]);
  const ms =
    (end == null ? now : typeof end === 'number' ? end : Date.parse(end)) -
    (typeof start === 'number' ? start : Date.parse(start));
  return <span className="tabular-nums">{Number.isFinite(ms) ? formatRunDuration(Math.max(0, ms)) : '—'}</span>;
}
