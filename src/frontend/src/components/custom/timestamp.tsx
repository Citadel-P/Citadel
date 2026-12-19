import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { EmptyValue } from '@/features/tags/components';
import { type DateTimeFormatter, parseCitadelDate } from '@/lib/date-time';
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
