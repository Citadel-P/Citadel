import { EmptyValue } from '@/features/tags/components';
import { CitadelIcons } from '@/lib/icons';
import {
  ActivityResourceType,
  ActorType,
  AlertResourceType,
  AutoUpdateStatus,
  ContainerStateStatus,
  ContainerStatView,
  LookupResourceType,
  PlatformStatus,
} from '@/api/generated/api.types';
import { PluralResourceMap } from '@/api/types';
import { Button } from '@/components/ui/button';
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from '@/components/ui/command';
import { DataTable } from '@/components/ui/data-table';
import {
  Pagination,
  PaginationContent,
  PaginationEllipsis,
  PaginationItem,
  PaginationLink,
  PaginationNext,
  PaginationPrevious,
} from '@/components/ui/pagination';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { Select, SelectContent, SelectItem, SelectSeparator, SelectTrigger, SelectValue } from '@/components/ui/select';
import { useMeasuredWidth, useRead } from '@/lib/hooks';
import { truncate } from '@/lib/truncate';
import { cn, filterBySplit, formatId, humanizeResourceLabel, normalizeDockerId, toFixedNumber } from '@/lib/utils';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import {
  ArrowRight,
  ArrowUpCircle,
  Bot,
  Boxes,
  Cable,
  Check,
  ChevronDown,
  CircleCheck,
  CircleQuestionMark,
  CircleX,
  Database,
  GitBranch,
  Hammer,
  HardDrive,
  Info,
  Layers,
  LoaderCircle,
  LucideIcon,
  Megaphone,
  Network,
  Plus,
  RefreshCcwDot,
  Rocket,
  Server,
  ServerCog,
  ServerPlus,
  Settings,
  Shield,
  Tags,
  Unlink,
  User,
  Users,
  FileBraces,
  X,
} from 'lucide-react';
import {
  useCallback,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from 'react';
import { Link } from 'react-router';
import { isPlatformPaused } from '@/lib/resource-capabilities';
import { Badge } from '../ui/badge';
import { MultiSelect, MultiSelectOption } from '../ui/multi-select';
import { useFormFieldAccessibility } from './form-field-accessibility';
import { getStateIconAppearance, StateIndicator } from './state-indicator';
import { statusIconClass, type StatusTone } from './status-tone';
import type { StatusStyle } from './status-resolver';
import { Tooltip, TooltipContent, TooltipTrigger } from '../ui/tooltip';
import { useCommandState } from 'cmdk';

export const OverflowCountBadge = ({
  count,
  className,
  title,
}: {
  count: number;
  className?: string;
  title?: string;
}) => {
  if (count <= 0) return null;

  return (
    <span
      className={cn('rounded-sm bg-accent/60 px-1.5 py-0.5 text-2xs text-muted-foreground', className)}
      title={title}>
      +{count}
    </span>
  );
};

export const IntegrationCard = ({
  title,
  subtitle,
  icon,
  footerLeft,
  footerRight,
  disabled = false,
  onEdit,
}: {
  title: ReactNode;
  subtitle: ReactNode;
  icon: ReactNode;
  footerLeft: ReactNode;
  footerRight: ReactNode;
  disabled?: boolean;
  onEdit: () => void;
}) => {
  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      onEdit();
    }
  };

  return (
    <div
      role="button"
      tabIndex={disabled ? -1 : 0}
      onClick={disabled ? undefined : onEdit}
      onKeyDown={handleKeyDown}
      aria-disabled={disabled}
      className={cn(
        'group relative bg-card rounded-lg border border-border p-(--surface-padding) hover:border-ring/50 hover:shadow-xs transition-all flex flex-col justify-between h-35',
        disabled ? 'hover:cursor-not-allowed opacity-70' : 'cursor-pointer',
      )}>
      <div className="flex items-start justify-between">
        <div className="flex min-w-0 items-center gap-3">
          {icon}
          <div className="min-w-0">
            <h3 className="truncate text-sm font-semibold">{title}</h3>
            <p className="truncate text-xs text-muted-foreground">{subtitle}</p>
          </div>
        </div>
      </div>

      <div className="mt-4 flex items-center justify-between border-t border-muted pt-4">
        {footerLeft}
        <div
          onClick={(event) => event.stopPropagation()}
          onKeyDown={(event) => event.stopPropagation()}
          role="presentation">
          {footerRight}
        </div>
      </div>
    </div>
  );
};

export const IntegrationAddCard = ({
  label,
  disabled = false,
  onClick,
}: {
  label: string;
  disabled?: boolean;
  onClick: () => void;
}) => (
  <button
    type="button"
    onClick={disabled ? undefined : onClick}
    disabled={disabled}
    className={cn(
      'flex h-35 flex-col items-center justify-center gap-3 rounded-lg border border-dashed bg-card/60 p-(--surface-padding) text-muted-foreground transition-colors',
      disabled ? 'hover:cursor-not-allowed opacity-70' : 'hover:border-ring/50 hover:bg-card hover:text-foreground',
    )}>
    <Plus className="h-5 w-5" />
    <span className="text-sm font-medium">{label}</span>
  </button>
);

const getLookupResourceName = (type: LookupResourceType | undefined) => {
  if (!type) return 'Resources';
  return type in PluralResourceMap
    ? humanizeResourceLabel(PluralResourceMap[type as keyof typeof PluralResourceMap])
    : 'Resources';
};

type SelectorIcon = React.ComponentType<{ className?: string }>;

function ResourceSelectorIcon({
  icon: Icon,
  tone,
  className,
}: {
  icon?: SelectorIcon;
  tone?: StatusTone;
  className?: string;
}) {
  return Icon ? <Icon aria-hidden className={cn('size-4 shrink-0', tone && statusIconClass[tone], className)} /> : null;
}

// cmdk keeps DOM focus on the search input while arrow keys move the active option.
function OptionStatusIcon({
  id,
  icon,
  status,
  onEscape,
}: {
  id: string;
  icon?: SelectorIcon;
  status: StatusStyle;
  onEscape: () => void;
}) {
  const active = useCommandState((state) => state.value === id);
  const element = <ResourceSelectorIcon icon={icon} tone={status.tone} className="mt-0.5" />;
  if (!active) return element;
  return (
    <Tooltip defaultOpen disableHoverableContent>
      <TooltipTrigger asChild>
        <span className="inline-flex">{element}</span>
      </TooltipTrigger>
      <TooltipContent side="left" hideWhenDetached className="pointer-events-none" onEscapeKeyDown={onEscape}>
        {status.tooltip}
      </TooltipContent>
    </Tooltip>
  );
}

export function ResourceSelectorField<T extends { id: string; name: string }>({
  id,
  'aria-label': ariaLabel,
  sourceType,
  targetType,
  selected,
  onSelect,
  items: providedItems,
  renderItem,
  getIcon,
  getStatus,
  disabled,
  align = 'start',
  placeholder,
  searchPlaceholder,
  className,
  onSearchChange,
  onOpenChange,
  sourceResourceId,
  platformId,
  queryEnabled = true,
  allowClear = true,
  clearLabel = 'None',
  clearSelected,
  emptyMessage = 'No results found.',
  loadingMessage,
  matchTriggerWidth,
  createAction,
  isItemDisabled,
  remote,
}: {
  id?: string;
  'aria-label'?: string;
  sourceType?: LookupResourceType;
  selected?: T | string | undefined;
  onSelect?: (item: T | undefined) => void;
  renderItem?: (item: T) => ReactNode;
  getIcon?: (item: T) => SelectorIcon | undefined;
  getStatus?: (item: T) => StatusStyle | undefined;
  disabled?: boolean;
  align?: 'start' | 'center' | 'end';
  placeholder?: string;
  searchPlaceholder?: string;
  className?: string;
  onSearchChange?: (search: string) => void;
  onOpenChange?: (open: boolean) => void;
  sourceResourceId?: string;
  platformId?: string;
  queryEnabled?: boolean;
  allowClear?: boolean;
  clearLabel?: string;
  /** Distinguish an explicit clear choice from a field that still needs a selection. */
  clearSelected?: boolean;
  emptyMessage?: ReactNode;
  loadingMessage?: string;
  matchTriggerWidth?: boolean;
  createAction?: { label: string; onSelect: () => void };
  isItemDisabled?: (item: T) => boolean;
  /** A remote search owns filtering and ordering across pages. */
  remote?: { more?: () => void; busy: boolean };
} & ({ targetType: LookupResourceType; items?: T[] } | { targetType?: never; items: T[] })) {
  const accessibility = useFormFieldAccessibility();
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState('');
  const { ref: triggerRef, width: contentWidth, measure } = useMeasuredWidth(matchTriggerWidth ? Infinity : 400);

  const read = useRead(
    `lookup`,
    targetType
      ? {
          query: {
            TargetResourceType: targetType,
            SourceResourceType: sourceType,
            SourceResourceId: sourceResourceId,
            PlatformId: platformId,
          },
        }
      : undefined,
    { enabled: queryEnabled && targetType !== undefined && providedItems === undefined },
  );
  const lookupItems = useMemo<T[]>(() => {
    const lookupData = read.data?.data as unknown;
    if (Array.isArray(lookupData)) {
      return lookupData as T[];
    }

    if (lookupData && typeof lookupData === 'object') {
      const firstValue = Object.values(lookupData as Record<string, unknown>).at(0);
      if (Array.isArray(firstValue)) {
        return firstValue as T[];
      }
    }

    return [];
  }, [read.data?.data]);
  const items = providedItems ?? lookupItems;
  const selectedItem =
    typeof selected === 'string'
      ? items.find((i) => i.id === selected || (i as unknown as { dockerImageId?: string }).dockerImageId === selected)
      : selected;

  const filtered = remote
    ? items
    : filterBySplit(items, search, (i) => i.name).sort((a, b) => a.name.localeCompare(b.name));
  const grouped = useMemo(() => {
    const entries = new Map<string, T[]>();
    for (const item of filtered) {
      const group = (item as T & { group?: string | null }).group ?? '';
      const current = entries.get(group);
      if (current) current.push(item);
      else entries.set(group, [item]);
    }
    return [...entries.entries()];
  }, [filtered]);

  const changeOpen = (next: boolean) => {
    setOpen(next);
    if (remote && !next) {
      setSearch('');
      onSearchChange?.('');
    }
    onOpenChange?.(next);
  };
  const handleSelect = (item: T | undefined) => {
    onSelect?.(item);
    changeOpen(false);
  };

  useLayoutEffect(() => {
    if (open) measure();
  }, [open, selectedItem, measure]);

  const defaultDisplay = (item: T | undefined) => (item?.name == '' ? `<id=${item?.id}>` : item?.name);
  const selectedStatus = selectedItem && !loadingMessage ? getStatus?.(selectedItem) : undefined;
  const statusId = useId();
  const describedBy = [accessibility?.describedBy, selectedStatus && statusId].filter(Boolean).join(' ') || undefined;
  const trigger = (
    <PopoverTrigger asChild>
      <Button
        id={id}
        ref={triggerRef as any}
        disabled={disabled || !!loadingMessage}
        variant="outline"
        role="combobox"
        aria-busy={!!loadingMessage}
        aria-expanded={open}
        aria-label={ariaLabel ?? accessibility?.label}
        aria-describedby={describedBy}
        aria-invalid={accessibility?.invalid || undefined}
        data-placeholder={selectedItem || clearSelected ? undefined : ''}
        className={cn(
          'flex justify-between gap-2 w-full max-w-lg font-normal data-placeholder:text-muted-foreground disabled:bg-muted shadow-xs',
          loadingMessage && 'disabled:opacity-100',
          className,
        )}>
        {!loadingMessage && selectedItem && getIcon && (
          <ResourceSelectorIcon icon={getIcon(selectedItem)} tone={selectedStatus?.tone} />
        )}
        <span
          className="min-w-0 flex-1 truncate text-left"
          title={selectedStatus ? undefined : (loadingMessage ?? defaultDisplay(selectedItem))}>
          {loadingMessage ?? defaultDisplay(selectedItem) ?? placeholder}
        </span>
        {loadingMessage ? (
          <LoaderCircle aria-hidden className="size-4 shrink-0 text-primary motion-safe:animate-spin" />
        ) : (
          <ChevronDown className="h-4 w-4 shrink-0 opacity-60" />
        )}
      </Button>
    </PopoverTrigger>
  );
  return (
    <Popover open={open} onOpenChange={changeOpen}>
      {selectedStatus && (
        <span hidden id={statusId}>
          {selectedStatus.tooltip}
        </span>
      )}
      {getStatus ? (
        <Tooltip delayDuration={300}>
          <TooltipTrigger asChild aria-describedby={describedBy}>
            {trigger}
          </TooltipTrigger>
          {!open && selectedStatus && (
            <TooltipContent>
              {defaultDisplay(selectedItem)} · {selectedStatus.tooltip}
            </TooltipContent>
          )}
        </Tooltip>
      ) : (
        trigger
      )}

      <PopoverContent
        align={align}
        className="w-full max-w-lg p-0"
        style={contentWidth ? { width: `${contentWidth}px` } : undefined}>
        <Command shouldFilter={false} defaultValue={selectedItem?.id ?? '__none__'}>
          <CommandInput
            placeholder={searchPlaceholder ?? `Search ${getLookupResourceName(targetType ?? sourceType)}`}
            value={search}
            onValueChange={(value) => {
              setSearch(value);
              onSearchChange?.(value);
            }}
          />

          <CommandList>
            <CommandEmpty>{emptyMessage}</CommandEmpty>

            <CommandGroup>
              {allowClear && !search && (
                <CommandItem
                  value="__none__"
                  onSelect={() => handleSelect(undefined)}
                  className="flex items-center justify-between cursor-pointer my-0.5 px-2 py-2 rounded-sm">
                  <span>{clearLabel}</span>
                  <Check
                    className={cn(
                      'h-4 w-4 transition-opacity',
                      (clearSelected ?? !selectedItem) ? 'opacity-100' : 'opacity-0',
                    )}
                  />
                </CommandItem>
              )}
            </CommandGroup>
            {grouped.map(([group, groupItems]) => (
              <CommandGroup key={group || '__ungrouped__'} heading={group || undefined}>
                {groupItems.map((item) => {
                  const isSelected = selectedItem?.id === item.id;
                  const status = getStatus?.(item);
                  return (
                    <CommandItem
                      key={item.id}
                      aria-description={status?.tooltip}
                      disabled={isItemDisabled?.(item)}
                      value={item.id}
                      onSelect={() => handleSelect(item)}
                      className="flex items-start justify-between cursor-pointer my-0.5 px-2 py-2 rounded-sm">
                      {getIcon &&
                        (status ? (
                          <OptionStatusIcon
                            id={item.id}
                            icon={getIcon(item)}
                            status={status}
                            onEscape={() => changeOpen(false)}
                          />
                        ) : (
                          <ResourceSelectorIcon icon={getIcon(item)} className="mt-0.5" />
                        ))}
                      <div className="min-w-0 flex-1">{renderItem?.(item) ?? <span>{defaultDisplay(item)}</span>}</div>
                      <Check className={cn('h-4 w-4 transition-opacity', isSelected ? 'opacity-100' : 'opacity-0')} />
                    </CommandItem>
                  );
                })}
              </CommandGroup>
            ))}
            {remote?.more && (
              <CommandGroup className="border-t">
                <CommandItem value="__more__" disabled={remote.busy} onSelect={remote.more}>
                  {remote.busy ? 'Loading…' : 'Load more'}
                </CommandItem>
              </CommandGroup>
            )}
            {createAction && (
              <CommandGroup className="border-t">
                <CommandItem
                  value="__create__"
                  onSelect={() => {
                    changeOpen(false);
                    createAction.onSelect();
                  }}>
                  <Plus aria-hidden />
                  {createAction.label}
                </CommandItem>
              </CommandGroup>
            )}
          </CommandList>
        </Command>
      </PopoverContent>
    </Popover>
  );
}

export function MultiResourceSelectorField<T extends { id: string; name: string }>({
  sourceType,
  targetType,
  selected,
  onSelect,
  items: providedItems,
  disabled,
  placeholder,
  platformId,
  className,
  valueKey = 'id',
  sourceResourceId,
  queryEnabled = true,
  disableUnselectedOptions = false,
}: {
  sourceType: LookupResourceType;
  targetType: LookupResourceType;
  selected?: string[] | T[];
  onSelect?: (items: T[]) => void;
  items?: T[];
  disabled?: boolean;
  align?: 'start' | 'center' | 'end';
  placeholder?: string;
  platformId?: string;
  className?: string;
  valueKey?: 'id' | 'name';
  sourceResourceId?: string;
  queryEnabled?: boolean;
  disableUnselectedOptions?: boolean;
}) {
  const resourceName = getLookupResourceName(sourceType);
  const read = useRead(
    `lookup`,
    {
      query: {
        TargetResourceType: targetType,
        SourceResourceType: sourceType,
        SourceResourceId: sourceResourceId,
        PlatformId: platformId,
      },
    },
    { enabled: queryEnabled && providedItems === undefined },
  );

  const lookupItems = useMemo<T[]>(() => {
    const lookupData = read.data?.data as unknown;
    if (Array.isArray(lookupData)) return lookupData as T[];

    if (lookupData && typeof lookupData === 'object') {
      const firstValue = Object.values(lookupData as Record<string, unknown>).at(0);
      if (Array.isArray(firstValue)) return firstValue as T[];
    }

    return [];
  }, [read.data?.data]);
  const items = providedItems ?? lookupItems;

  const getValue = useCallback((item: T) => (valueKey === 'name' ? item.name : item.id), [valueKey]);

  const selectedIds = useMemo(() => {
    if (!selected) return [];
    return selected.map((s) => {
      if (typeof s !== 'string') return getValue(s);
      if (valueKey === 'name') {
        const match = items.find((item) => item.id === s || item.name === s);
        return match ? match.name : s;
      }
      return s;
    });
  }, [selected, getValue, items, valueKey]);

  const options: MultiSelectOption[] = useMemo(
    () =>
      items
        .map((item) => {
          const value = getValue(item);
          return {
            label: item.name,
            value,
            disabled: disableUnselectedOptions && !selectedIds.includes(value),
          };
        })
        .sort((a, b) => a.label.localeCompare(b.label)),
    [disableUnselectedOptions, getValue, items, selectedIds],
  );

  const handleValueChange = (newIds: string[]) => {
    const newSelectedItems = items.filter((item) => newIds.includes(getValue(item)));
    onSelect?.(newSelectedItems);
  };

  return (
    <MultiSelect
      options={options}
      defaultValue={selectedIds}
      onValueChange={handleValueChange}
      placeholder={
        read.isLoading && providedItems === undefined ? 'Loading...' : (placeholder ?? `Select ${resourceName}...`)
      }
      disabled={disabled || (read.isLoading && providedItems === undefined)}
      maxWidth="32rem"
      className={cn('w-full font-normal shadow-xs', className)}
      searchable={true}
      maxCount={3}
      resetOnDefaultValueChange={true}
      animation={0}
    />
  );
}

export const extractIds = (value: unknown): string[] => {
  if (!Array.isArray(value)) return [];

  return value.flatMap((item) => {
    if (typeof item === 'string') {
      return item;
    }

    if (item && typeof item === 'object' && 'id' in item) {
      const id = (item as { id?: unknown }).id;
      if (typeof id === 'string') {
        return id;
      }
    }

    return [];
  });
};

type IdSearchMultiSelectOption = {
  label: string;
  value: string;
};

export const IdSearchMultiSelectField = ({
  value,
  onChange,
  options,
  isLoading,
  searchValue,
  onSearchValueChange,
  loadingPlaceholder,
  selectPlaceholder,
  searchingEmptyIndicator,
  emptyIndicator,
}: {
  value: string[] | null;
  onChange: (ids: string[]) => void;
  options: IdSearchMultiSelectOption[];
  isLoading: boolean;
  searchValue: string;
  onSearchValueChange: (value: string) => void;
  loadingPlaceholder: string;
  selectPlaceholder: string;
  searchingEmptyIndicator: string;
  emptyIndicator: string;
}) => {
  return (
    <div className="max-w-lg">
      <MultiSelect
        options={options}
        defaultValue={(value ?? []).map(String)}
        onValueChange={onChange}
        placeholder={isLoading ? loadingPlaceholder : selectPlaceholder}
        searchable
        searchValue={searchValue}
        onSearchValueChange={onSearchValueChange}
        disableLocalSearchFilter
        emptyIndicator={isLoading ? searchingEmptyIndicator : emptyIndicator}
        maxCount={5}
        animation={0}
        resetOnDefaultValueChange={true}
      />
    </div>
  );
};

export const DockerLabelsSection = ({ labels }: { labels: Record<string, string> | undefined }) => {
  if (!labels) return null;
  const entries = Object.entries(labels);
  if (entries.length === 0) return null;
  return (
    <Section title="Labels" Icon={Tags}>
      <div className="flex gap-2 flex-wrap">
        <KeyPairEntries items={labels} />
      </div>
    </Section>
  );
};

export const KeyPairEntries = ({ items }: { items: Record<string, string> | undefined }) => {
  if (!items) return null;
  const entries = Object.entries(items);
  if (entries.length === 0) return null;
  return (
    <div className="flex gap-2 flex-wrap">
      {entries.map(([key, value]) => (
        <Badge key={key} variant="secondary" className="flex gap-1">
          <span className="text-muted-foreground">{key}</span>
          <span className="text-muted-foreground">=</span>
          <span title={value} className="font-medium text-nowrap max-w-50 overflow-hidden text-ellipsis">
            {value}
          </span>
        </Badge>
      ))}
    </div>
  );
};

export const Section = ({ Icon, title, children }: { Icon: LucideIcon; title: string; children: React.ReactNode }) => {
  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-row items-center gap-2">
        <Icon width={14} height={14} className="text-muted-foreground" />
        <div className="text-sm font-semibold text-muted-foreground leading-none">{title}</div>
      </div>
      {children}
    </div>
  );
};

export const DockerContainerCell = ({
  name,
  id,
  state,
  platformId,
}: {
  name: string;
  id: string;
  state: string;
  platformId: string;
}) => (
  <div className="flex flex-wrap gap-1 items-center">
    <StateIndicator value={state ?? ContainerStateStatus.Exited} kind="container" />
    <Link to={`/platforms/${platformId}/containers/${normalizeDockerId(id)}`} className="table-link" title={name}>
      {truncate(name?.replace(/^\//, ''), 24)}
    </Link>
  </div>
);

export const DockerImageCell = ({ children }: { children: React.ReactNode }) => (
  <div className="flex flex-wrap gap-2 items-center text-foreground">
    <HardDrive width={13} height={13} className="text-primary" />
    {children}
  </div>
);

export const DockerNetworksCell = ({
  networks,
  platformId,
}: {
  networks?: Record<string, string>;
  platformId?: string;
}) => {
  if (!networks || Object.keys(networks).length === 0) return <EmptyValue />;

  return (
    <div className="text-foreground gap-2 flex flex-wrap items-center">
      <Network width={13} height={13} className="text-primary" />
      {Object.entries(networks).map(([name, id]) => (
        <Link to={`/platforms/${platformId}/networks/${formatId(id)}`} key={id} title={name} className="table-link">
          {truncate(name, 24)}
        </Link>
      ))}
    </div>
  );
};

export const DockerVolumesCell = ({ volumes, platformId }: { volumes?: string[]; platformId?: string }) => {
  if (!volumes || volumes.length === 0) return <EmptyValue />;

  return (
    <div className="text-foreground gap-2 flex flex-wrap items-center">
      <Database width={13} height={13} className="text-primary" />
      {volumes.map((volume) => (
        <Link to={`/platforms/${platformId}/volumes/${volume}`} title={volume} key={volume} className="table-link">
          {truncate(volume, 12)}
        </Link>
      ))}
    </div>
  );
};

export const UPDATE_STATUS_UI: Record<
  AutoUpdateStatus,
  {
    label: string;
    Icon: React.ComponentType<{ width?: number; height?: number; className?: string }>;
    className: string;
  }
> = {
  [AutoUpdateStatus.Unknown]: {
    label: 'Unknown',
    Icon: CircleQuestionMark,
    className: 'text-foreground/80',
  },
  [AutoUpdateStatus.UpToDate]: {
    label: 'Up to date',
    Icon: CircleCheck,
    className: 'text-status-success',
  },
  [AutoUpdateStatus.Failed]: {
    label: 'Failed',
    Icon: CircleX,
    className: 'text-status-danger',
  },
  [AutoUpdateStatus.UpdateAvailable]: {
    label: 'Update Available',
    Icon: Info,
    className: 'text-status-warning',
  },
  [AutoUpdateStatus.Updating]: {
    label: 'Updating...',
    Icon: RefreshCcwDot,
    className: 'text-status-info',
  },
};

export const UpdateStatusIcon = ({ updateStatus }: { updateStatus: AutoUpdateStatus }) => {
  const { Icon, className } = UPDATE_STATUS_UI[updateStatus];

  return <Icon width={14} height={14} className={className} />;
};

export const UpdateAvailableNotice = ({
  title = 'Update available:',
  actionLabel,
  targetLabel,
  sourceLabel,
  sourceTitle,
  currentLabel,
  nextLabel,
  currentTitle,
  nextTitle,
  children,
  dismissible = true,
  actions,
}: {
  title?: string;
  actionLabel?: string;
  targetLabel: string;
  sourceLabel?: ReactNode;
  sourceTitle?: string | null;
  currentLabel?: ReactNode;
  nextLabel?: ReactNode;
  currentTitle?: string | null;
  nextTitle?: string | null;
  children?: ReactNode;
  dismissible?: boolean;
  actions?: ReactNode;
}) => {
  const [dismissed, setDismissed] = useState(false);

  if (dismissible && dismissed) return null;

  return (
    <div className="flex flex-wrap items-start gap-x-4 gap-y-2 rounded-md border border-status-warning-border bg-status-warning-subtle px-4 py-3">
      <div className={cn('flex min-w-0 flex-1 gap-3', actions && 'basis-72')}>
        <ArrowUpCircle className="mt-0.5 size-4 shrink-0 text-status-warning" />
        <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted-foreground">
          <span className="font-medium text-foreground">{title}</span>
          {actionLabel && (
            <span>
              Click <span className="font-mono text-foreground/80">{actionLabel}</span> to apply the update to this{' '}
              {targetLabel}.
            </span>
          )}
          {sourceLabel ? (
            <span className="truncate text-xs text-muted-foreground" title={sourceTitle ?? undefined}>
              {sourceLabel}
            </span>
          ) : null}
          {currentLabel || nextLabel ? (
            <div className="flex shrink-0 items-center gap-1.5">
              {currentLabel ? (
                <span className="text-xs text-muted-foreground line-through" title={currentTitle ?? undefined}>
                  {currentLabel}
                </span>
              ) : null}
              {currentLabel && nextLabel ? <ArrowRight className="h-3 w-3 text-muted-foreground" /> : null}
              {nextLabel ? (
                <span className="text-xs font-medium text-status-warning-foreground" title={nextTitle ?? undefined}>
                  {nextLabel}
                </span>
              ) : null}
            </div>
          ) : null}
          {children}
        </div>
      </div>

      <div className="ml-auto flex shrink-0 items-center gap-2">
        {actions}
        {dismissible ? (
          <button
            type="button"
            onClick={() => setDismissed(true)}
            className="shrink-0 rounded-md p-1 text-muted-foreground transition-colors hover:bg-status-warning-border/40 hover:text-foreground"
            aria-label="Dismiss">
            <X className="h-4 w-4" />
          </button>
        ) : null}
      </div>
    </div>
  );
};

export { MemoryUsageCell } from './memory-usage-cell';

export const CPUCell = ({
  state,
  stats,
  className,
}: {
  state: ContainerStateStatus;
  stats?: Partial<ContainerStatView> | null;
  className?: string;
}) => {
  if (state !== ContainerStateStatus.Running) {
    return <EmptyValue className={className} />;
  }
  return (
    <span className={cn('inline-block min-w-14 text-sm', className)}>
      {stats?.cpuUsage ? toFixedNumber(stats?.cpuUsage as number, 'percent') : '0%'}
    </span>
  );
};

export const PlatformStatusCell = ({
  status,
  id,
  name,
}: {
  status: PlatformStatus;
  id: string;
  name: string | undefined;
}) => {
  return (
    <div className="flex flex-row items-center gap-2">
      <Server width={13} height={13} className={getStateIconAppearance(status, 'platform').className} />
      <Link to={`/platforms/edit/${id}`} className="table-link" title={name}>
        {name}
      </Link>
      {isPlatformPaused(status) && <StateIndicator kind="platform" value={status} variant="badge" />}
    </div>
  );
};

export const ActorCell = ({ type, name }: { type: ActorType; name: string | undefined }) => {
  return (
    <div className="flex flex-row items-center gap-2">
      {type === ActorType.User && <User width={13} height={13} className="text-foreground/80" />}
      {type === ActorType.System && <Settings width={13} height={13} className="text-foreground/80" />}
      {name}
    </div>
  );
};

type TargetReference = {
  resourceType: ActivityResourceType | AlertResourceType;
  resourceId: string | undefined;
  resourceName: string | undefined;
  dockerNodeId?: string | null;
};

const targetConfig = ({ resourceType, resourceId, resourceName, dockerNodeId }: TargetReference) => {
  const resourceConfig: Partial<Record<string, { Icon: any; path: string }>> = {
    [ActivityResourceType.Workflow]: { Icon: CitadelIcons.Workflow, path: `/workflows/edit/${resourceId}/` },
    [ActivityResourceType.Dashboard]: { Icon: CitadelIcons.Dashboard, path: `/dashboards/${resourceId}` },
    [ActivityResourceType.AlertRule]: { Icon: Megaphone, path: `/alert-rules/edit/${resourceId}` },
    [ActivityResourceType.Deployment]: { Icon: Rocket, path: `/deployments/edit/${resourceId}` },
    [ActivityResourceType.Registry]: { Icon: Cable, path: `/registries/edit/${resourceId}` },
    [ActivityResourceType.Platform]: { Icon: Server, path: `/platforms/edit/${resourceId}` },
    [ActivityResourceType.Stack]: { Icon: Layers, path: `/stacks/edit/${resourceId}` },
    [ActivityResourceType.SwarmService]: { Icon: Boxes, path: `/swarm-services/edit/${resourceId}` },
    [ActivityResourceType.GitRepository]: { Icon: GitBranch, path: `/git-repos/edit/${resourceId}` },
    [ActivityResourceType.Script]: { Icon: FileBraces, path: `/scripts/edit/${resourceId}` },
    [ActivityResourceType.Build]: { Icon: Hammer, path: `/builds/edit/${resourceId}` },
    [ActivityResourceType.BuildAgentPool]: { Icon: ServerPlus, path: `/build-pools/edit/${resourceId}` },
    [ActivityResourceType.BackupPolicy]: {
      Icon: CitadelIcons.BackupPolicy,
      path: `/backup-policies/edit/${resourceId}`,
    },
    [ActivityResourceType.User]: { Icon: User, path: `/access/users/edit/${resourceId}` },
    [ActivityResourceType.Team]: { Icon: Users, path: `/access/teams/edit/${resourceId}` },
    [ActivityResourceType.Updates]: { Icon: Server, path: '/updates' },
    [ActivityResourceType.Instance]: { Icon: ServerCog, path: '/instance' },
    [ActivityResourceType.Role]: { Icon: Shield, path: '/access/roles' },
    [ActivityResourceType.ServiceAccount]: {
      Icon: Bot,
      path: `/access/service-accounts/edit/${resourceId}`,
    },
    [ActivityResourceType.Volume]: {
      Icon: Database,
      path: resourceName
        ? `/platforms/${resourceId}/volumes/${encodeURIComponent(resourceName)}${dockerNodeId ? `?dockerNodeId=${encodeURIComponent(dockerNodeId)}` : ''}`
        : `/platforms/${resourceId}/volumes`,
    },
  };

  return resourceConfig[resourceType];
};

export const targetPath = (target: TargetReference) => targetConfig(target)?.path;

export const TargetCell = ({ resourcePath, ...target }: TargetReference & { resourcePath?: string | null }) => {
  const config = targetConfig(target);
  if (!config) return null;
  const { Icon, path } = config;
  const href = resourcePath?.startsWith(`${path}#`) || resourcePath?.startsWith(`${path}?`) ? resourcePath : path;

  return (
    <div className="flex flex-row items-center gap-2">
      <Icon width={13} height={13} className="text-foreground/80" />
      <Link to={href} className="table-link">
        {target.resourceName}
      </Link>
    </div>
  );
};

type PaginationControlsProps = {
  currentPage: number;
  totalPages: number;
  onPageChange: (page: number) => void;
  className?: string;
  ariaLabel?: string;
};

export const PaginationControls = ({
  currentPage,
  totalPages,
  onPageChange,
  className,
  ariaLabel = 'pagination',
}: PaginationControlsProps) => {
  const pageItems = useMemo(() => buildPageItems(currentPage, totalPages), [currentPage, totalPages]);

  if (totalPages <= 1) return null;

  return (
    <Pagination className={className} aria-label={ariaLabel}>
      <PaginationContent>
        <PaginationItem>
          <PaginationPrevious
            size={'sm'}
            href="#"
            onClick={(event) => {
              event.preventDefault();
              onPageChange(currentPage - 1);
            }}
            aria-disabled={currentPage <= 1}
            className={currentPage <= 1 ? 'pointer-events-none opacity-50' : undefined}
          />
        </PaginationItem>
        {pageItems.map((item, index) =>
          item === 'ellipsis' ? (
            <PaginationItem key={`ellipsis-${index}`}>
              <PaginationEllipsis />
            </PaginationItem>
          ) : (
            <PaginationItem key={item}>
              <PaginationLink
                size={'sm'}
                href="#"
                isActive={item === currentPage}
                onClick={(event) => {
                  event.preventDefault();
                  onPageChange(item);
                }}>
                {item}
              </PaginationLink>
            </PaginationItem>
          ),
        )}
        <PaginationItem>
          <PaginationNext
            size={'sm'}
            href="#"
            onClick={(event) => {
              event.preventDefault();
              onPageChange(currentPage + 1);
            }}
            aria-disabled={currentPage >= totalPages}
            className={currentPage >= totalPages ? 'pointer-events-none opacity-50' : undefined}
          />
        </PaginationItem>
      </PaginationContent>
    </Pagination>
  );
};

const buildPageItems = (currentPage: number, totalPages: number) => {
  const pages = new Set<number>();
  pages.add(1);
  pages.add(totalPages);
  pages.add(currentPage);
  pages.add(currentPage - 1);
  pages.add(currentPage + 1);

  const sorted = Array.from(pages)
    .filter((page) => page >= 1 && page <= totalPages)
    .sort((a, b) => a - b);

  const items: Array<number | 'ellipsis'> = [];
  for (let i = 0; i < sorted.length; i += 1) {
    const page = sorted[i];
    const prev = sorted[i - 1];
    if (prev && page - prev > 1) items.push('ellipsis');
    items.push(page);
  }

  return items;
};

export const filterBarClassName =
  'grid w-full grid-cols-1 gap-2 sm:ml-auto sm:w-fit sm:grid-cols-2 sm:justify-items-end xl:flex xl:flex-wrap xl:items-center xl:justify-end xl:gap-4';

export const filterFieldClassName = 'w-full min-w-0 sm:w-[220px]';

export const FilterBar = ({ children }: { children: React.ReactNode }) => {
  return <div className={filterBarClassName}>{children}</div>;
};

export function TablePagination({
  currentPage,
  totalPages,
  pageSize,
  onPageChange,
  onPageSizeChange,
  showPageSize,
  ariaLabel,
}: Omit<PaginationControlsProps, 'className'> & {
  pageSize: number;
  onPageSizeChange: (value: string) => void;
  showPageSize: boolean;
}) {
  return (
    <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
      <PaginationControls
        currentPage={currentPage}
        totalPages={totalPages}
        onPageChange={onPageChange}
        className="justify-start"
        ariaLabel={ariaLabel}
      />
      {showPageSize && (
        <SelectField
          value={String(pageSize)}
          options={pageSizeOptions}
          onChange={onPageSizeChange}
          placeholder="Page Size"
          allLabel="Page Size"
          selectableLabel={false}
        />
      )}
    </div>
  );
}

type PagedDataTableProps<TData extends { id?: string | null }> = {
  columns: ColumnDef<StockFeatures, TData>[];
  data: TData[];
  isLoading: boolean;
  query: { page: number; pageSize: number };
  setQuery: (patch: Partial<{ page: number; pageSize: number }>) => void;
  totalCount?: number | string | null;
  showPagination?: boolean;
  mobileColumns?: string[];
  onSelectionChange?: (selectedRows: TData[]) => void;
  getRowId?: (row: TData) => string;
  enableRowSelection?: (row: TData) => boolean;
};

export function PagedDataTable<TData extends { id?: string | null }>({
  columns,
  data,
  isLoading,
  query,
  setQuery,
  totalCount,
  showPagination = true,
  mobileColumns,
  onSelectionChange,
  getRowId,
  enableRowSelection,
}: PagedDataTableProps<TData>) {
  const tableTopRef = useRef<HTMLDivElement | null>(null);
  const totalPages = Math.max(1, Math.ceil(Number(totalCount ?? 0) / query.pageSize));

  const goToPage = (page: number) => {
    if (page < 1 || page > totalPages || page === query.page) return;
    setQuery({ page });
    requestAnimationFrame(() => {
      tableTopRef.current?.scrollIntoView({ behavior: 'smooth', block: 'start' });
    });
  };

  const handlePageSizeChange = (value: string) => {
    setQuery({ page: 1, pageSize: Number(value) });
  };

  return (
    <div className="flex flex-col gap-4" ref={tableTopRef}>
      <DataTable
        mobileColumns={mobileColumns}
        columns={columns}
        data={data}
        isLoading={isLoading}
        onSelectionChange={onSelectionChange}
        getRowId={getRowId}
        enableRowSelection={enableRowSelection}
      />
      {showPagination && (
        <TablePagination
          currentPage={query.page}
          totalPages={totalPages}
          pageSize={query.pageSize}
          onPageChange={goToPage}
          onPageSizeChange={handlePageSizeChange}
          showPageSize={totalPages > 1}
        />
      )}
    </div>
  );
}

export function SelectField({
  value,
  onChange,
  options,
  placeholder,
  allLabel,
  allIcon: AllIcon,
  selectableLabel = true,
  className,
  triggerClassName,
  'aria-label': ariaLabel,
  disabled,
}: {
  value: string;
  onChange: (value: string) => void;
  options: (string | { value: string; label: string; icon?: React.ComponentType<{ className?: string }> })[];
  placeholder: string;
  allLabel: string;
  allIcon?: React.ComponentType<{ className?: string }>;
  selectableLabel?: boolean;
  className?: string;
  triggerClassName?: string;
  'aria-label'?: string;
  disabled?: boolean;
}) {
  return (
    <div className={cn('min-w-50', className)}>
      <Select value={value} onValueChange={onChange} disabled={disabled}>
        <SelectTrigger aria-label={ariaLabel} className={cn('w-full', triggerClassName)}>
          <SelectValue placeholder={placeholder} />
        </SelectTrigger>
        <SelectContent>
          {selectableLabel ? (
            <>
              <SelectItem value="All">
                <div className="flex items-center gap-3">
                  {AllIcon && <AllIcon className="size-3.5 text-muted-foreground" />}
                  <span>{allLabel}</span>
                </div>
              </SelectItem>
              <SelectSeparator />
            </>
          ) : (
            <span className="p-2 text-muted-foreground text-sm">{allLabel}</span>
          )}
          {options.map((option) => {
            if (typeof option === 'string') {
              return (
                <SelectItem key={option} value={option}>
                  {option}
                </SelectItem>
              );
            }
            const Icon = option.icon;
            return (
              <SelectItem key={option.value} value={option.value}>
                <div className="flex items-center gap-3">
                  {Icon && <Icon className="size-3.5 text-muted-foreground" />}
                  <span>{option.label}</span>
                </div>
              </SelectItem>
            );
          })}
        </SelectContent>
      </Select>
    </div>
  );
}

export function UnmanagedResourceIcon({ title }: { title: string }) {
  return (
    <span
      className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-sm text-muted-foreground"
      title={title}>
      <Unlink className="h-3 w-3" aria-label={title} />
    </span>
  );
}

export const pageSizeOptions = [
  { value: '25', label: '25' },
  { value: '50', label: '50' },
  { value: '100', label: '100' },
  { value: '200', label: '200' },
];
