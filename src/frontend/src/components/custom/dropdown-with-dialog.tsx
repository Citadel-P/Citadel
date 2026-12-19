import { Loader2, MoreHorizontal } from 'lucide-react';
import { Button } from '../ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '../ui/dropdown-menu';
import { cn } from '@/lib/utils';
import { forwardRef, ReactNode, startTransition, useRef, useState } from 'react';
import { ActionWithDialog } from './action-with-dialog';
import React from 'react';
import { ActionData, DropdownActionComponent } from '@/pages/types';

export interface DropdownAction {
  id: string;
  label: string;
  icon: React.ReactElement;
  onClick: () => void;
  disabled?: boolean;
  danger?: boolean;
  separatorBefore?: boolean;
}

interface DropdownActionsProps {
  items: DropdownAction[];
}

export const DropdownActions = ({ items }: DropdownActionsProps) => (
  <DropdownMenu>
    <DropdownMenuTrigger asChild>
      <Button variant="ghost" size="icon-sm" className="p-0 md:size-8">
        <span className="sr-only">Open menu</span>
        <MoreHorizontal className="h-4 w-4" />
      </Button>
    </DropdownMenuTrigger>
    <DropdownMenuContent align="end" className="w-38 drop-shadow-md shadow-custom pt-2 pb-2">
      {items.map((action) => (
        <div key={action.id}>
          {action.separatorBefore && <DropdownMenuSeparator />}
          <DropdownMenuItem
            onClick={action.onClick}
            disabled={action.disabled}
            className={cn(
              'grow rounded-sm px-3 py-2 text-xs font-semibold text-foreground/70',
              action.danger ? 'text-destructive hover:text-destructive!' : '',
            )}>
            {action.icon}
            <span>{action.label}</span>
          </DropdownMenuItem>
        </div>
      ))}
    </DropdownMenuContent>
  </DropdownMenu>
);

export const RowActionMenu = <T extends { id: string }>({
  actions,
  resource,
  contentClassName,
  onAction,
}: {
  actions: Record<string, DropdownActionComponent<T>>;
  resource: T;
  contentClassName?: string;
  onAction?: (action: { key: string; data?: ActionData }) => void;
}) => {
  const [confirmation, setConfirmation] = useState<ActionData>();

  return (
    <>
      <RowActionDropdown
        actions={actions}
        resource={resource}
        contentClassName={contentClassName}
        onActionSelect={(action) => {
          if (action.key === 'confirm') {
            setConfirmation(action.data);
            return;
          }

          onAction?.(action);
        }}
      />
      {confirmation && (
        <ActionWithDialog
          {...confirmation}
          open
          renderTrigger={false}
          onOpenChange={(open) => {
            if (!open) setConfirmation(undefined);
          }}
        />
      )}
    </>
  );
};

export const RowActionDropdown = <T,>({
  actions,
  resource,
  contentClassName,
  onActionSelect,
}: {
  actions: Record<string, DropdownActionComponent<T>>;
  resource: T;
  contentClassName?: string;
  onActionSelect: (action: { key: string; data?: ActionData }) => void;
}) => {
  const entries = Object.entries(actions);
  const openingConfirmation = useRef(false);

  return (
    <DropdownMenu
      onOpenChange={(open) => {
        if (open) openingConfirmation.current = false;
      }}>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="icon-sm" className="p-0 md:size-8">
          <span className="sr-only">Open menu</span>
          <MoreHorizontal className="h-4 w-4" />
        </Button>
      </DropdownMenuTrigger>

      <DropdownMenuContent
        align="end"
        className={cn('w-38 py-2', contentClassName)}
        onCloseAutoFocus={(event) => {
          // The confirmation owns focus; the closing menu must not reclaim it.
          if (openingConfirmation.current) event.preventDefault();
        }}>
        {entries.map(([key, Action]) => (
          <Action
            key={key}
            resource={resource}
            onAction={(actionKey, data) => {
              openingConfirmation.current = actionKey === 'confirm';
              onActionSelect({ key: actionKey, data });
            }}
          />
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
};

export const DropdownActionButton = forwardRef<
  HTMLDivElement,
  {
    title: string;
    icon: ReactNode;
    iconPosition?: 'left' | 'right';
    disabled?: boolean;
    className?: string;
    onClick?: () => void;
    loading?: boolean;
    inset?: boolean;
    separatorBefore?: boolean;
    variant?: 'default' | 'destructive' | 'link' | 'outline' | 'secondary' | 'ghost' | null | undefined;
  }
>(
  (
    {
      title,
      icon,
      iconPosition = 'left',
      disabled,
      className,
      loading,
      onClick,
      inset,
      separatorBefore,
      variant = 'default',
    },
    ref,
  ) => {
    const iconClasses = cn('w-4 h-4', loading && 'animate-spin', variant === 'destructive' && 'text-destructive');

    const renderIcon = loading ? (
      <Loader2 className={iconClasses} />
    ) : React.isValidElement(icon) ? (
      React.cloneElement(icon as React.ReactElement<React.SVGProps<SVGSVGElement>>, {
        className: cn((icon.props as any).className, iconClasses),
      })
    ) : (
      icon
    );

    const handleClick = () => {
      startTransition(() => onClick?.());
    };

    return (
      <>
        {separatorBefore && <DropdownMenuSeparator />}
        <DropdownMenuItem
          variant={variant === 'destructive' ? 'destructive' : 'default'}
          inset={inset}
          className={cn(
            'flex items-center gap-3 cursor-pointer px-3 py-2 text-sm',
            disabled && 'opacity-50 cursor-not-allowed',
            className,
          )}
          onSelect={handleClick}
          disabled={disabled || loading}
          ref={ref}>
          {iconPosition === 'left' && renderIcon}
          <span>{title}</span>
          {iconPosition === 'right' && renderIcon}
        </DropdownMenuItem>
      </>
    );
  },
);

DropdownActionButton.displayName = 'DropdownActionButton';
