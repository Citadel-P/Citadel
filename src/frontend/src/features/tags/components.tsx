import { ResourceFilterChip, ResourceFilterDropdown } from '@/components/custom/resource-filter';
import { ResourcesTagsTagSummary, TagView } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { Label } from '@/components/ui/label';
import { Switch } from '@/components/ui/switch';
import { Command, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from '@/components/ui/command';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { useMutate, useRead } from '@/lib/hooks';
import { byteTransform } from '@/lib/bytes.helper';
import { cn } from '@/lib/utils';
import { useQueryClient } from '@tanstack/react-query';
import { LoaderCircle, Plus, Tag, X } from 'lucide-react';
import { CompactHeader } from '@/lib/context/compact-header';
import { useContext, useMemo, useState, type ReactNode } from 'react';
import { useSearchParams } from 'react-router';
import { tagTint } from './tag-colors';
import { toast } from 'sonner';
import { OverflowCountBadge } from '@/components/custom/common';
import { KnownResourceName } from '@/api/types';

const TAG_QUERY_KEY = 'tags';

export const TagDot = ({ color }: { color: string }) => (
  <span aria-hidden="true" className="size-2 shrink-0 rounded-full" style={{ backgroundColor: color }} />
);

export const useResourceTagFilter = (active = true) => {
  const [searchParams, setSearchParams] = useSearchParams();
  const tokens = useMemo(
    () =>
      active
        ? [...searchParams]
            .filter(([key]) => key.toLowerCase() === TAG_QUERY_KEY)
            .map(([, value]) => value.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, ''))
            .sort()
        : [],
    [active, searchParams],
  );
  const filter = useResolvedTagFilter(tokens);

  const setSelectedTagNames = (tagNames: string[]) => {
    setSearchParams((current) => {
      const next = new URLSearchParams(current);
      for (const key of [...next.keys()]) if (key.toLowerCase() === TAG_QUERY_KEY) next.delete(key);
      next.delete('page');
      next.delete('cursor');
      tagNames.forEach((tagName) => next.append(TAG_QUERY_KEY, tagName));
      return next;
    });
  };

  return { ...filter, setSelectedTagNames };
};

export const useResolvedTagFilter = (tokens: string[]) => {
  const resolution = useRead(
    'resolveTagFilter',
    { query: { tags: tokens } },
    {
      enabled: tokens.length > 0,
      staleTime: Infinity,
      retry: false,
    },
  );
  const keys = resolution.data?.data;
  const selection = useMemo(() => {
    const byKey = new Map<string, string>();
    for (const token of tokens) {
      const comparison = keys && Object.hasOwn(keys, token) ? keys[token] : token;
      if (!byKey.has(comparison)) byKey.set(comparison, token);
    }
    return byKey;
  }, [keys, tokens]);
  const selectedTagNames = useMemo(() => {
    if (!keys) return tokens;
    const names = [...selection.keys()].sort();
    // Folding a Unicode name can expand its encoded length. Preserve a valid
    // literal for transmission when its comparison key cannot itself be sent.
    const params = new URLSearchParams(names.map((name) => [TAG_QUERY_KEY, name]));
    return names.some((name) => Array.from(name).length > 128) || params.toString().length > 4096
      ? [...selection.values()]
      : names;
  }, [keys, selection, tokens]);
  const filterReady = !tokens.length || !!keys || resolution.isError;

  return { selectedTagNames, selection, filterReady };
};

export const ResourceTagFilter = () => {
  const { selection, setSelectedTagNames } = useResourceTagFilter();
  return <TagNameFilter selection={selection} setSelectedTagNames={setSelectedTagNames} />;
};

export const TagNameFilter = ({
  selection,
  setSelectedTagNames,
}: {
  selection: Map<string, string>;
  setSelectedTagNames: (names: string[]) => void;
}) => {
  const [open, setOpen] = useState(false);
  const { data, isLoading } = useRead('listTags');
  const tags = useMemo(() => data?.data.tags ?? [], [data?.data.tags]);
  const availableTags = useMemo(() => tags.filter((tag) => !selection.has(tag.normalizedName)), [selection, tags]);
  const selectTag = (tagName: string) => setSelectedTagNames([...selection.values(), tagName]);
  const removeTag = (key: string) =>
    setSelectedTagNames([...selection].filter(([k]) => k !== key).map(([, name]) => name));

  return (
    <div className="flex min-w-0 flex-wrap items-center gap-2">
      {[...selection].map(([key, name]) => {
        const tag = tags.find((item) => item.normalizedName === key);
        const label = tag?.name ?? (name || 'Empty tag');
        return (
          <ResourceFilterChip
            key={name}
            className="max-w-40"
            style={tag ? tagTint(tag.color) : undefined}
            icon={tag && <TagDot color={tag.color} />}
            label={`Remove ${label} tag filter`}
            onClick={() => removeTag(key)}>
            {label}
          </ResourceFilterChip>
        );
      })}
      {selection.size > 0 && (
        <Button variant="ghost" size="sm" onClick={() => setSelectedTagNames([])}>
          Clear filters
        </Button>
      )}
      <ResourceFilterDropdown
        label="Tag"
        icon={Tag}
        disabled={isLoading}
        open={open}
        onOpenChange={setOpen}
        searchPlaceholder="Search tags..."
        emptyMessage={availableTags.length === 0 ? 'No more tags.' : 'No tags found.'}
        filter={tagSearchFilter}>
        <CommandGroup>
          {availableTags.map((tag) => (
            <CommandItem key={tag.id} value={tag.name} onSelect={() => selectTag(tag.name)} className="cursor-pointer">
              <span
                className="size-3 shrink-0 rounded-full border border-border"
                style={{ backgroundColor: tag.color }}
              />
              <span className="truncate">{tag.name}</span>
            </CommandItem>
          ))}
        </CommandGroup>
      </ResourceFilterDropdown>
    </div>
  );
};

type PickedTag = { key: string; name: string; color?: string };

export const TagPicker = ({
  label,
  selected,
  available,
  onAdd,
  onRemove,
  disabled,
  addDisabled,
  busy,
  align = 'start',
  addLabel = 'Add tag',
  showAddLabel = false,
  removeLabel,
  className,
}: {
  label?: string;
  selected: PickedTag[];
  available: TagView[];
  onAdd: (tag: TagView) => void;
  onRemove: (key: string) => void;
  disabled?: boolean;
  addDisabled?: boolean;
  busy?: boolean;
  align?: 'start' | 'end';
  addLabel?: string;
  showAddLabel?: boolean;
  removeLabel?: (name: string) => string;
  className?: string;
}) => {
  const [open, setOpen] = useState(false);
  return (
    <div className={cn('flex min-w-0 flex-wrap items-center gap-2', className)}>
      {label && <span className="text-xs font-medium text-muted-foreground">{label}</span>}
      {selected.map((tag) => (
        <button
          key={tag.key}
          type="button"
          className="inline-flex h-8 max-w-36 items-center gap-1.5 rounded-sm border border-border px-2 text-xs font-medium shadow-xs"
          style={tag.color ? tagTint(tag.color) : undefined}
          title={`Remove ${tag.name} tag`}
          aria-label={removeLabel?.(tag.name)}
          disabled={disabled}
          onClick={() => onRemove(tag.key)}>
          {tag.color && <TagDot color={tag.color} />}
          <span className="truncate">{tag.name}</span>
          <X aria-hidden="true" className="size-3 shrink-0 text-muted-foreground" />
        </button>
      ))}
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>
          <Button
            type="button"
            size={showAddLabel ? 'sm' : 'icon-sm'}
            variant="outline"
            className="rounded-sm"
            disabled={disabled || addDisabled}>
            {busy ? <LoaderCircle className="size-3.5 animate-spin" /> : <Plus className="size-3.5" />}
            <span className={showAddLabel ? undefined : 'sr-only'}>{addLabel}</span>
          </Button>
        </PopoverTrigger>
        <PopoverContent align={align} className="w-72 p-0">
          <Command filter={tagSearchFilter}>
            <CommandInput placeholder="Search tags..." />
            <CommandList className="max-h-72 overscroll-contain" onWheel={(event) => event.stopPropagation()}>
              <CommandEmpty>{available.length === 0 ? 'No more tags.' : 'No tags found.'}</CommandEmpty>
              <CommandGroup>
                {available.map((tag) => (
                  <CommandItem key={tag.id} value={tag.name} onSelect={() => onAdd(tag)} className="cursor-pointer">
                    <span
                      className="size-3 shrink-0 rounded-full border border-border"
                      style={{ backgroundColor: tag.color }}
                    />
                    <span className="truncate">{tag.name}</span>
                  </CommandItem>
                ))}
              </CommandGroup>
            </CommandList>
          </Command>
        </PopoverContent>
      </Popover>
    </div>
  );
};

export const ResourceTagSelector = ({
  value,
  onChange,
  disabled,
  showAddLabel,
}: {
  value?: string[] | null;
  onChange: (tagIds: string[]) => void;
  disabled?: boolean;
  showAddLabel?: boolean;
}) => {
  const { data, isLoading } = useRead('listTags');
  const tags = useMemo(() => data?.data.tags ?? [], [data?.data.tags]);
  const selectedTagIds = useMemo(() => value ?? [], [value]);
  const selectedTags = useMemo(() => {
    const selected = new Set(selectedTagIds);
    return tags.filter((tag) => selected.has(tag.id));
  }, [selectedTagIds, tags]);

  const availableTags = useMemo(() => {
    const selected = new Set(selectedTagIds);
    return tags.filter((tag) => !selected.has(tag.id));
  }, [selectedTagIds, tags]);

  const selectTag = (tagId: string) => onChange([...selectedTagIds, tagId]);
  const removeTag = (tagId: string) => onChange(selectedTagIds.filter((id) => id !== tagId));

  return (
    <TagPicker
      className="max-w-lg"
      showAddLabel={showAddLabel}
      selected={selectedTags.map((tag) => ({ key: tag.id, name: tag.name, color: tag.color }))}
      available={availableTags}
      onAdd={(tag) => selectTag(tag.id)}
      onRemove={removeTag}
      disabled={disabled}
      addDisabled={isLoading || tags.length === 0}
      busy={isLoading}
    />
  );
};

export const TagChips = ({ tags, max = 3 }: { tags?: ResourcesTagsTagSummary[] | TagView[] | null; max?: number }) => {
  const visibleTags = tags?.slice(0, max) ?? [];
  const hiddenCount = Math.max((tags?.length ?? 0) - visibleTags.length, 0);

  if (!tags || tags.length === 0) {
    return <EmptyValue className="text-sm" />;
  }

  return (
    <div className="flex max-w-64 flex-wrap items-center gap-1.5">
      {visibleTags.map((tag) => (
        <span
          key={tag.id}
          className="inline-flex h-6 max-w-32 items-center gap-1.5 rounded-sm border px-2 text-xs font-medium text-foreground"
          style={tagTint(tag.color)}
          title={tag.name}>
          <TagDot color={tag.color} />
          <span className="truncate">{tag.name}</span>
        </span>
      ))}
      <OverflowCountBadge
        count={hiddenCount}
        className="bg-transparent px-0 py-0 text-xs"
        title={`${hiddenCount} more tags`}
      />
    </div>
  );
};

type EditableResourceType =
  | 'Deployment'
  | 'Stack'
  | 'GitRepository'
  | 'Platform'
  | 'Credential'
  | 'Registry'
  | 'Script'
  | 'Build'
  | 'BuildAgentPool'
  | 'BackupPolicy'
  | 'SwarmService';

const replaceTagEndpoint = {
  Deployment: 'replaceDeploymentTags',
  Stack: 'replaceStackTags',
  GitRepository: 'replaceGitRepositoryTags',
  Platform: 'replacePlatformTags',
  Credential: 'replaceCredentialTags',
  Registry: 'replaceRegistryTags',
  Script: 'replaceScriptTags',
  Build: 'replaceBuildTags',
  BuildAgentPool: 'replaceBuildAgentPoolTags',
  BackupPolicy: 'replaceBackupPolicyTags',
  SwarmService: 'replaceSwarmServiceTags',
} as const satisfies Record<EditableResourceType, KnownResourceName>;

// Tag assignments affect list membership, resource details, and tag usage counts.
const tagResourceReads = {
  Deployment: ['listDeployments', 'getDeployment', 'getDeploymentConfig', 'getDeploymentTags'],
  Stack: ['listStacks', 'getStack', 'getStackConfig', 'getStackTags'],
  GitRepository: ['listGitRepositories', 'getGitRepository', 'getGitRepositoryConfig', 'getGitRepositoryTags'],
  Platform: ['listPlatforms', 'getPlatfom', 'getPlatformTags'],
  Credential: ['listCredentials', 'getCredentialConfig', 'getCredentialTags'],
  Registry: ['listRegistries', 'getRegistryConfig', 'getRegistryTags'],
  Script: ['listScripts', 'getScript', 'getScriptTags'],
  Build: ['listBuildProjects', 'getBuildProject', 'getBuildTags'],
  BuildAgentPool: ['listBuildAgentPools', 'getBuildAgentPool', 'getBuildAgentPoolTags'],
  BackupPolicy: ['listBackupPolicies', 'getBackupPolicy', 'getBackupPolicyTags'],
  SwarmService: ['listManagedSwarmServices', 'getManagedSwarmService', 'getSwarmServiceTags'],
} as const satisfies Record<EditableResourceType, readonly KnownResourceName[]>;

export const SwitchFilter = ({
  id,
  label,
  checked,
  onCheckedChange,
  ariaLabel,
  className,
}: {
  id: string;
  label: string;
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  ariaLabel?: string;
  className?: string;
}) => (
  <div
    className={cn(
      'inline-flex h-(--control-height) items-center gap-2 rounded-sm border bg-transparent px-2.5',
      className,
    )}>
    <Switch id={id} checked={checked} onCheckedChange={onCheckedChange} aria-label={ariaLabel} />
    <Label htmlFor={id} className="whitespace-nowrap text-sm font-medium text-foreground">
      {label}
    </Label>
  </div>
);

export const EmptyValue = ({
  className,
  centered = false,
  title,
}: {
  className?: string;
  centered?: boolean;
  title?: string;
}) => (
  <span
    className={cn('text-muted-foreground', centered && 'inline-flex size-4 items-center justify-center', className)}
    title={title}>
    -
  </span>
);

export const ByteSize = ({ value }: { value: number | null | undefined }) => {
  if (value == null || !Number.isFinite(value) || value < 0) return <EmptyValue />;
  const [amount, unit] = String(byteTransform(value, 2)).split(' ');
  return (
    <span>
      {amount} <span className="text-muted-foreground">{unit}</span>
    </span>
  );
};

export const ByteUsage = ({ used, limit }: { used: number | null | undefined; limit: number | null | undefined }) => (
  <span className="inline-block min-w-40">
    <ByteSize value={used} />
    <span className="text-muted-foreground">
      {' / '}
      <ByteSize value={limit} />
    </span>
  </span>
);

export const PageTitle = ({ children }: { children: ReactNode }) => (
  <h1 className="min-w-0 max-w-full text-xl font-semibold tracking-tight wrap-anywhere">{children}</h1>
);

export const ResourceHeaderTagsEditor = ({
  resourceType,
  resourceId,
  tags,
  disabled,
}: {
  resourceType: EditableResourceType;
  resourceId: string;
  tags?: ResourcesTagsTagSummary[] | null;
  disabled?: boolean;
}) => {
  const queryClient = useQueryClient();
  const replaceTags = useMutate(replaceTagEndpoint[resourceType] as any);
  const replace = async (tagIds: string[], successMessage: string) => {
    await replaceTags.mutateAsync(buildReplaceVariables(resourceType, resourceId, tagIds) as any);
    toast.success(successMessage);
    const [list, ...details] = tagResourceReads[resourceType];
    await queryClient.invalidateQueries({
      predicate: ({ queryKey }) => {
        const [key, args] = queryKey as [string, { id?: string; deploymentId?: string; stackId?: string }?];
        return (
          key === 'listTags' ||
          key === list ||
          (details.some((detail) => detail === key) && (args?.id ?? args?.deploymentId ?? args?.stackId) === resourceId)
        );
      },
    });
  };

  return <HeaderTagPicker tags={tags} disabled={disabled} pending={replaceTags.isPending} onReplace={replace} />;
};

export function HeaderTagPicker({
  tags,
  tagIds,
  disabled,
  pending,
  onReplace,
}: {
  tags?: ResourcesTagsTagSummary[] | null;
  disabled?: boolean;
  tagIds?: string[];
  pending: boolean;
  onReplace: (ids: string[], message: string) => Promise<void>;
}) {
  const { data, isLoading } = useRead('listTags');
  const compact = useContext(CompactHeader);
  const allTags = useMemo(() => data?.data.tags ?? [], [data?.data.tags]);
  const initialTagIds = useMemo(() => tagIds ?? tags?.map((tag) => tag.id) ?? [], [tags, tagIds]);
  const initialTagIdsKey = useMemo(() => getTagIdsKey(initialTagIds), [initialTagIds]);
  const [draft, setDraft] = useState(() => ({ key: initialTagIdsKey, tagIds: initialTagIds }));
  const selectedTagIds = draft.key === initialTagIdsKey ? draft.tagIds : initialTagIds;

  const selectedTags = useMemo(() => {
    const knownTags = new Map(allTags.map((tag) => [tag.id, tag]));
    return selectedTagIds
      .map((tagId) => knownTags.get(tagId) ?? tags?.find((tag) => tag.id === tagId))
      .filter((tag): tag is ResourcesTagsTagSummary | TagView => Boolean(tag));
  }, [allTags, selectedTagIds, tags]);

  const availableTags = useMemo(() => {
    const selected = new Set(selectedTagIds);
    return allTags.filter((tag) => !selected.has(tag.id));
  }, [allTags, selectedTagIds]);

  const replace = (tagIds: string[], message: string) => {
    setDraft({ key: initialTagIdsKey, tagIds });
    void onReplace(tagIds, message).catch(() => setDraft({ key: initialTagIdsKey, tagIds: initialTagIds }));
  };
  const selectTag = (tagId: string) => replace([...selectedTagIds, tagId], 'Tag added');
  const removeTag = (tagId: string) =>
    replace(
      selectedTagIds.filter((id) => id !== tagId),
      'Tag removed',
    );
  const isDisabled = disabled || isLoading || pending;

  if (compact) return selectedTags.length ? <TagChips tags={selectedTags} /> : null;
  if (!isLoading && allTags.length === 0 && selectedTags.length === 0) return null;

  return (
    <TagPicker
      label="Tags:"
      align="end"
      selected={selectedTags.map((tag) => ({ key: tag.id, name: tag.name, color: tag.color }))}
      available={availableTags}
      onAdd={(tag) => selectTag(tag.id)}
      onRemove={removeTag}
      disabled={isDisabled}
      busy={pending}
    />
  );
}

const getTagIdsKey = (tagIds: string[]) => [...tagIds].sort().join('|');

const tagSearchFilter = (value: string, search: string) => {
  if (!search.trim()) return 1;
  return value.toLowerCase().includes(search.toLowerCase()) ? 1 : 0;
};

const buildReplaceVariables = (resourceType: EditableResourceType, resourceId: string, tagIds: string[]) => {
  const data = { tagIds };

  switch (resourceType) {
    case 'Deployment':
      return { deploymentId: resourceId, data };
    case 'Stack':
      return { stackId: resourceId, data };
    case 'GitRepository':
    case 'Platform':
    case 'Credential':
    case 'Registry':
    case 'Script':
    case 'Build':
    case 'BuildAgentPool':
    case 'BackupPolicy':
    case 'SwarmService':
      return { id: resourceId, data };
    default:
      return assertUnknownEditableResource(resourceType);
  }
};

const assertUnknownEditableResource = (resourceType: never): never => {
  throw new Error(`Unsupported editable tag resource: ${resourceType}`);
};
