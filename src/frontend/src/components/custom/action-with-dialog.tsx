import {
  ComponentProps,
  createContext,
  forwardRef,
  ReactNode,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
} from 'react';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '../ui/dialog';
import { toast } from 'sonner';
import { Input } from '../ui/input';
import { Button } from '../ui/button';
import { cn } from '@/lib/utils';
import { Info, Loader2 } from 'lucide-react';
import { useSelectedResources } from '@/lib/atoms';
import { ResourceType } from '@/api/types';
import { useConfirmByName, useDialogHotkeys } from '@/lib/hooks';
import { Tooltip, TooltipContent, TooltipTrigger } from '../ui/tooltip';

type ButtonVariant = ComponentProps<typeof Button>['variant'];

const triggerVariant = (variant: ButtonVariant) => (variant === 'destructive' ? 'destructive-outline' : variant);

export const ActionHintPlacement = createContext<'top' | 'left' | 'inline' | 'silent' | undefined>(undefined);

export const ActionButton = forwardRef<
  HTMLButtonElement,
  {
    variant?: ButtonVariant;
    size?: 'default' | 'sm' | 'lg' | 'icon' | null | undefined;
    title: string;
    icon: ReactNode;
    iconPosition?: 'left' | 'right';
    disabled?: boolean;
    className?: string;
    onClick?: React.MouseEventHandler<HTMLButtonElement>;
    onBlur?: React.FocusEventHandler<HTMLButtonElement>;
    loading?: boolean;
    disabledReason?: string;
    hint?: string;
  }
>(
  (
    {
      variant,
      size,
      title,
      icon,
      iconPosition = 'right',
      disabled,
      disabledReason,
      hint,
      className,
      loading,
      onClick,
      onBlur,
    },
    ref,
  ) => {
    const placement = useContext(ActionHintPlacement);
    const renderIcon = loading ? <Loader2 className="w-4 h-4 animate-spin" /> : icon;

    const button = (
      <Button
        size={size}
        variant={variant || 'secondary'}
        className={cn(
          'flex flex-1 shrink-0 items-center gap-2 rounded-sm text-xs max-w-47.5',
          iconPosition === 'left' ? 'justify-center' : 'justify-between',
          className,
        )}
        onClick={onClick}
        onBlur={onBlur}
        aria-busy={loading || undefined}
        aria-description={disabled && placement === 'silent' ? disabledReason : undefined}
        disabled={disabled || loading}
        ref={ref}>
        {iconPosition === 'left' && renderIcon}
        <span>{title}</span>
        {iconPosition === 'right' && renderIcon}
      </Button>
    );

    if (placement === 'silent') return button;
    if (disabled && disabledReason && placement === 'inline') {
      return (
        <span className="relative flex flex-col">
          {button}
          <details name="selection-action-reason" className="text-xs text-muted-foreground">
            <summary
              aria-label={`Why is ${title} unavailable?`}
              className="absolute inset-x-0 top-0 flex h-(--control-height) cursor-pointer items-center justify-end rounded-sm px-2 focus-visible:ring-2 focus-visible:ring-ring">
              <Info className="size-4" aria-hidden="true" />
            </summary>
            <span className="block px-3 pb-2">{disabledReason}</span>
          </details>
        </span>
      );
    }
    if (!disabled && hint) {
      return (
        <Tooltip>
          <TooltipTrigger asChild>{button}</TooltipTrigger>
          <TooltipContent>{hint}</TooltipContent>
        </Tooltip>
      );
    }
    if (!disabled || !disabledReason) return button;

    return (
      <Tooltip disableHoverableContent={!!placement}>
        <TooltipTrigger asChild>
          {/* Disabled buttons cannot receive focus; this wrapper exposes their reason to keyboard users. */}
          {/* eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex */}
          <span className="inline-flex min-w-max flex-1 cursor-not-allowed" tabIndex={0}>
            {button}
          </span>
        </TooltipTrigger>
        <TooltipContent
          side={placement === 'left' ? 'left' : 'top'}
          sideOffset={placement === 'left' ? 14 : 4}
          className={cn(placement && 'pointer-events-none', placement === 'left' && 'max-w-56')}>
          {disabledReason}
        </TooltipContent>
      </Tooltip>
    );
  },
);

export const ConfirmButton = forwardRef<
  HTMLButtonElement,
  {
    variant?: ButtonVariant;
    size?: 'default' | 'sm' | 'lg' | 'icon' | null | undefined;
    title: string;
    icon: ReactNode;
    onClick?: React.MouseEventHandler<HTMLButtonElement>;
    loading?: boolean;
    disabled?: boolean;
    className?: string;
  }
>(({ variant, size, title, icon, disabled, loading, onClick, className }, ref) => {
  return (
    <ActionButton
      ref={ref}
      variant={variant}
      size={size}
      title={title}
      icon={icon}
      iconPosition="left"
      disabled={disabled}
      onClick={(e) => {
        e.stopPropagation();
        onClick?.(e);
      }}
      loading={loading}
      className={cn('max-w-none sm:min-w-28 sm:flex-none', className)}
    />
  );
});

const ActionSelectionList = ({ items }: { items: { id: string; name: string }[] }) => (
  <ul className="max-h-60 list-disc space-y-1.5 overflow-y-auto rounded-md border bg-secondary/60 py-3 ps-7 pe-3 text-sm wrap-anywhere whitespace-normal marker:text-muted-foreground">
    {items.map((item) => (
      <li key={item.id}>{item.name}</li>
    ))}
  </ul>
);

export const ActionWithDialog = ({
  name,
  title,
  icon,
  iconPosition,
  disabled,
  disabledReason,
  onClick,
  additional,
  targetClassName,
  pendingHint,
  loading,
  variant,
  open: controlledOpen,
  onOpenChange,
  renderTrigger = true,
  description,
  items,
}: {
  name: string;
  title: string;
  icon: ReactNode;
  iconPosition?: 'left' | 'right';
  disabled?: boolean;
  disabledReason?: string;
  onClick?: () => void | Promise<unknown>;
  additional?: ReactNode;
  targetClassName?: string;
  pendingHint?: string;
  loading?: boolean;
  variant?: ButtonVariant;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  renderTrigger?: boolean;
  description?: ReactNode;
  items?: { id: string; name: string }[];
}) => {
  const [internalOpen, setInternalOpen] = useState(false);
  const open = controlledOpen ?? internalOpen;
  const setOpen = useCallback(
    (nextOpen: boolean) => {
      if (controlledOpen === undefined) setInternalOpen(nextOpen);
      onOpenChange?.(nextOpen);
    },
    [controlledOpen, onOpenChange],
  );
  const confirmButtonRef = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const { input, setInput, isLoading, isConfirmDisabled, handleConfirm } = useConfirmByName({
    name,
    disabled,
    onConfirm: onClick,
    onClose: () => setOpen(false),
    open,
  });

  useDialogHotkeys({
    enabled: open,
    onConfirm: handleConfirm,
    onCancel: () => setOpen(false),
    confirmDisabled: isConfirmDisabled,
    confirmButtonRef,
  });
  useEffect(() => {
    if (open) setInput('');
  }, [open, setInput]);

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      {renderTrigger && (
        <DialogTrigger asChild>
          <ActionButton
            hint={pendingHint}
            className={cn(
              targetClassName,
              pendingHint && !disabled && !loading && !isLoading && 'motion-safe:animate-pending-action',
            )}
            title={title}
            icon={icon}
            iconPosition={iconPosition}
            disabled={disabled}
            disabledReason={disabledReason}
            onClick={() => setOpen(true)}
            loading={isLoading || loading}
            variant={triggerVariant(variant)}
          />
        </DialogTrigger>
      )}
      <DialogContent
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          inputRef.current?.focus();
        }}>
        <DialogHeader className="text-left">
          <DialogTitle>Confirm {title}</DialogTitle>
          {description && <DialogDescription>{description}</DialogDescription>}
        </DialogHeader>
        <div className="flex flex-col gap-4">
          {items && <ActionSelectionList items={items} />}
          <p className="wrap-anywhere whitespace-normal">
            Please enter{' '}
            <button
              type="button"
              aria-label={`Copy ${name}`}
              className="font-bold underline decoration-dotted"
              onClick={() => {
                void navigator.clipboard.writeText(name);
                toast(`Copied "${name}" to clipboard!`);
              }}>
              {name}
            </button>{' '}
            below to confirm this action.
            <br />
            <span className="text-xs text-muted-foreground">You may click the name in bold to copy it</span>
          </p>
          <Input
            ref={inputRef}
            aria-label={`Enter ${name} to confirm`}
            value={input}
            onChange={(e) => setInput(e.target.value)}
            className="focus-visible:ring-1"
          />
          {additional}
        </div>
        <DialogFooter>
          <ConfirmButton
            ref={confirmButtonRef}
            title={title}
            icon={icon}
            disabled={isConfirmDisabled}
            variant={variant}
            onClick={handleConfirm}
            loading={isLoading}
          />
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
};

export const ActionGroup = <T extends { id: string; name: string }>({
  actions,
  resource,
}: {
  actions: Record<string, React.ComponentType<{ resource: T; targetClassName?: string }>>;
  resource: T;
}) => {
  const entries = Object.entries(actions);

  return (
    <div className="inline-flex overflow-hidden border border-border rounded-lg">
      {entries.map(([key, Action]) => {
        return (
          <div key={key} className={cn('border-r border-border last:border-r-0')}>
            <Action resource={resource} />
          </div>
        );
      })}
    </div>
  );
};

export const GroupActionWithDialog = <T extends { id: string; name: string }>({
  name,
  type,
  title,
  icon,
  iconPosition,
  disabled,
  disabledReason,
  onClick,
  additional,
  targetClassName,
  variant,
  description,
}: {
  name: string;
  title: string;
  type: ResourceType;
  icon: ReactNode;
  iconPosition?: 'left' | 'right';
  disabled?: boolean;
  disabledReason?: string;
  onClick?: () => void | Promise<unknown>;
  additional?: ReactNode;
  targetClassName?: string;
  variant?: ButtonVariant;
  description?: ReactNode;
}) => {
  const [open, setOpen] = useState(false);
  const confirmButtonRef = useRef<HTMLButtonElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [selected, _] = useSelectedResources<T>(type);
  const { input, setInput, isLoading, isConfirmDisabled, handleConfirm, reset } = useConfirmByName({
    name,
    disabled,
    onConfirm: onClick,
    onClose: () => setOpen(false),
    open,
  });
  useDialogHotkeys({
    enabled: open,
    onConfirm: handleConfirm,
    onCancel: () => setOpen(false),
    confirmDisabled: isConfirmDisabled,
    confirmButtonRef,
  });
  return (
    <Dialog
      open={open}
      onOpenChange={(open) => {
        setOpen(open);
        reset();
      }}>
      <DialogTrigger asChild>
        <ActionButton
          className={targetClassName}
          title={title}
          icon={icon}
          iconPosition={iconPosition}
          disabled={disabled}
          disabledReason={disabledReason}
          onClick={() => setOpen(true)}
          loading={isLoading}
          variant={triggerVariant(variant)}
        />
      </DialogTrigger>
      <DialogContent
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          inputRef.current?.focus();
        }}>
        <DialogHeader className="text-left">
          <DialogTitle>Confirm {title}</DialogTitle>
          {description && <DialogDescription>{description}</DialogDescription>}
        </DialogHeader>
        <div className="-mx-1 flex flex-col gap-4 overflow-x-auto px-1 whitespace-nowrap">
          <ActionSelectionList items={selected} />
          <p className="wrap-anywhere whitespace-normal">
            Please enter{' '}
            <button
              type="button"
              aria-label={`Copy ${name}`}
              className="font-bold underline decoration-dotted"
              onClick={() => {
                void navigator.clipboard.writeText(name);
                toast(`Copied "${name}" to clipboard!`);
              }}>
              {name}
            </button>{' '}
            below to confirm this action.
            <br />
            <span className="text-xs text-muted-foreground">You may click the name in bold to copy it</span>
          </p>
          <div className="pb-1">
            <Input
              ref={inputRef}
              value={input}
              onChange={(e) => setInput(e.target.value)}
              className="focus-visible:ring-1"
            />
            {additional}
          </div>
        </div>
        <DialogFooter>
          <ConfirmButton
            ref={confirmButtonRef}
            title={title}
            icon={icon}
            variant={variant}
            disabled={isConfirmDisabled}
            loading={isLoading}
            onClick={handleConfirm}
          />
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
};

ActionButton.displayName = 'ActionButton';

ConfirmButton.displayName = 'ConfirmButton';
