import { CircleCheck, CircleHelp, Clock, TriangleAlert } from 'lucide-react';
import type { ReactNode } from 'react';
import { ActionButton } from '@/components/custom/action-with-dialog';
import { statusBadgeClass, statusIconClass } from '@/components/custom/status-tone';
import { cn } from '@/lib/utils';

const icons = { success: CircleCheck, warning: TriangleAlert, unknown: CircleHelp, info: Clock };

export function SecurityCheckButton({
  canCheck,
  disabled,
  title,
  icon,
  onClick,
}: {
  canCheck: boolean;
  disabled: boolean;
  title: string;
  icon: ReactNode;
  onClick: () => void;
}) {
  return (
    <ActionButton
      variant="outline"
      size="sm"
      iconPosition="left"
      title={title}
      icon={icon}
      disabled={!canCheck || disabled}
      disabledReason={canCheck ? undefined : 'Requires Platform Write and Manage Platform security.'}
      onClick={onClick}
    />
  );
}

export function SecurityCheckSummary({
  tone,
  title,
  children,
}: {
  tone: keyof typeof icons;
  title: ReactNode;
  children: ReactNode;
}) {
  const Icon = icons[tone];
  return (
    <div className="flex items-start gap-3">
      <span className={cn('grid size-10 shrink-0 place-items-center rounded-lg border', statusBadgeClass[tone])}>
        <Icon aria-hidden className={cn('size-5', statusIconClass[tone])} />
      </span>
      <div className="min-w-0 space-y-1">
        <div className="flex min-h-6 flex-wrap items-center gap-x-2 gap-y-1 text-md font-semibold">{title}</div>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">{children}</div>
      </div>
    </div>
  );
}
