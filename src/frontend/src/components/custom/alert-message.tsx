import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { Timestamp } from '@/components/custom/timestamp';
import { InfoIcon, Check, TriangleAlert, AlertCircle, X, Clock } from 'lucide-react';
import { JSX, ReactNode, useState } from 'react';
import { cn } from '@/lib/utils';

interface AlertMessageProps {
  title?: string;
  children?: string | ReactNode;
  date?: Date | number | string;
  type: 'success' | 'info' | 'warning' | 'error';
  dismissible?: boolean;
  onDismiss?: () => void;
  className?: string;
  action?: ReactNode;
  defaultExpanded?: boolean;
}

export const AlertMessage = ({
  type,
  title,
  children,
  dismissible,
  onDismiss,
  className,
  date,
  action,
  defaultExpanded = false,
}: AlertMessageProps): JSX.Element | null => {
  const [dismissed, setDismissed] = useState(false);
  const [isExpanded, setIsExpanded] = useState(defaultExpanded);

  if (dismissed) return null;

  const handleDismiss = () => {
    setDismissed(true);
    onDismiss?.();
  };

  const alertConfig = {
    success: {
      alertTitle: title,
      Icon: Check,
      containerClass: 'border-status-success-border bg-status-success-subtle',
      iconClass: 'text-status-success',
      closeClass: 'hover:bg-status-success-border/40 hover:text-status-success-foreground',
    },
    info: {
      alertTitle: title,
      Icon: InfoIcon,
      containerClass: 'border-status-info-border bg-status-info-subtle',
      iconClass: 'text-status-info',
      closeClass: 'hover:bg-status-info-border/40 hover:text-status-info-foreground',
    },
    warning: {
      alertTitle: title,
      Icon: AlertCircle,
      containerClass: 'border-status-warning-border bg-status-warning-subtle',
      iconClass: 'text-status-warning',
      closeClass: 'hover:bg-status-warning-border/40 hover:text-status-warning-foreground',
    },
    error: {
      alertTitle: title,
      Icon: TriangleAlert,
      containerClass: 'border-status-danger-border bg-status-danger-subtle',
      iconClass: 'text-status-danger',
      closeClass: 'hover:bg-status-danger-border/40 hover:text-status-danger-foreground',
    },
  };

  const { alertTitle, Icon, containerClass, iconClass, closeClass } = alertConfig[type];

  return (
    <div
      className={cn(
        'flex flex-wrap justify-between gap-x-4 gap-y-2 rounded-md border px-4 py-3 my-2 w-full transition-all',
        isExpanded ? 'items-start' : 'items-center',
        containerClass,
        className,
      )}>
      <div className={cn('flex min-w-0 flex-1 basis-64 gap-3', !isExpanded && 'sm:items-center')}>
        <Icon className={cn('mt-0.5 size-4 shrink-0', iconClass, !isExpanded && 'sm:mt-0')} />
        <div
          className={cn(
            'flex min-w-0 flex-1 flex-col items-start gap-1 text-sm text-foreground/90 wrap-anywhere transition-all',
            !isExpanded && 'sm:flex-row sm:items-center sm:gap-2',
          )}>
          {alertTitle && <span className="font-medium text-foreground/90 shrink-0">{alertTitle}</span>}
          {alertTitle && children && !isExpanded && (
            <span className="text-muted-foreground/40 hidden sm:inline shrink-0">•</span>
          )}
          {children && (
            <div
              className={cn(
                'w-full min-w-0 text-muted-foreground transition-colors',
                !isExpanded &&
                  'cursor-pointer hover:text-muted-foreground/80 max-sm:line-clamp-4 sm:truncate sm:[&>span]:whitespace-nowrap',
              )}
              role={isExpanded ? undefined : 'button'}
              tabIndex={isExpanded ? undefined : 0}
              onKeyDown={(event) => {
                if (!isExpanded && (event.key === 'Enter' || event.key === ' ')) {
                  event.preventDefault();
                  setIsExpanded(true);
                }
              }}
              onClick={() => !isExpanded && setIsExpanded(true)}
              title={isExpanded ? undefined : 'Click to expand'}>
              {children}
            </div>
          )}
        </div>
      </div>

      <div className="ml-auto flex max-w-full flex-wrap items-center gap-2 empty:hidden">
        {action}
        {date && (
          <div className="flex flex-wrap gap-2 items-center text-muted-foreground">
            <Clock width={13} height={13} />
            <AlertTimestamp date={date} />
          </div>
        )}

        {dismissible && (
          <button
            type="button"
            onClick={handleDismiss}
            className={cn('shrink-0 rounded-md p-1 text-muted-foreground transition-colors', closeClass)}
            aria-label="Dismiss">
            <X className="h-4 w-4" />
          </button>
        )}
      </div>
    </div>
  );
};

function AlertTimestamp({ date }: { date: Date | number | string }) {
  const formatDateTime = useProfileDateTimeFormatter();
  return <Timestamp value={date} formatDateTime={formatDateTime} className="text-xs text-inherit" />;
}
