import { formEditorClass, FieldInput, FieldSelect } from '@/components/custom/form-builder';
import { useState, useMemo } from 'react';
import { MonacoToArrayEditor } from '@/lib/monaco';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { GitBranch, Loader2, Search } from 'lucide-react';
import { toast } from 'sonner';

export const normalizeGitPath = (value: string) => value.trim().replaceAll('\\', '/');

export const shortSha = (value?: string | null) => (value ? value.slice(0, 12) : '-');

export const validateGitPath = (value?: string | null, { requireFile = false }: { requireFile?: boolean } = {}) => {
  const path = value?.trim();
  if (!path) return null;

  if (path.startsWith('/') || /^[a-zA-Z]:[\\/]/.test(path)) return 'Use a path relative to the repository root.';
  if (path.split(/[\\/]+/).some((segment) => segment === '..')) return 'Path cannot leave the repository root.';
  if (path.includes('\0')) return 'Path contains an invalid character.';
  if (requireFile && path.endsWith('/')) return 'Path must point to a file, not a directory.';

  return null;
};

export const validateGitPathList = (
  value: unknown,
  { required = false, requireFile = false }: { required?: boolean; requireFile?: boolean } = {},
) => {
  if (!Array.isArray(value)) return required ? 'At least one path is required.' : null;

  const paths = value.map((item) => String(item ?? '').trim()).filter(Boolean);
  if (required && paths.length === 0) return 'At least one path is required.';

  const duplicates = new Set<string>();
  for (const path of paths) {
    const error = validateGitPath(path, { requireFile });
    if (error) return `${path}: ${error}`;

    const normalized = normalizeGitPath(path).toLowerCase();
    if (duplicates.has(normalized)) return `${path}: duplicate path.`;
    duplicates.add(normalized);
  }

  return null;
};

export const validateGitPathItem =
  ({ requireFile = false }: { requireFile?: boolean } = {}) =>
  (path: string) => {
    const error = validateGitPath(path, { requireFile });
    return error ? `${path}: ${error}` : null;
  };

export const isFullCommitSha = (value: string) => /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/i.test(value);

export const validateCommitSha = (value?: string | null) =>
  !value || isFullCommitSha(value) ? null : 'Enter a full 40- or 64-character Git commit SHA.';

export const duplicatePathMessage = (path: string) => `${path}: duplicate path.`;

const validateDiscoveredPath = (path: string, discoveredPaths: string[], discoveryReady: boolean, label: string) => {
  if (!discoveryReady) return null;

  const allowed = new Set(discoveredPaths.map(normalizeGitPath));
  const normalized = normalizeGitPath(path);

  return allowed.has(normalized) ? null : `${path}: not found in discovered ${label}.`;
};

export const validateDiscoveredPathList = (
  value: unknown,
  discoveredPaths: string[],
  discoveryReady: boolean,
  label: string,
) => {
  if (!discoveryReady || !Array.isArray(value)) return null;

  for (const path of value.map((item) => String(item ?? '').trim()).filter(Boolean)) {
    const error = validateDiscoveredPath(path, discoveredPaths, discoveryReady, label);
    if (error) return error;
  }

  return null;
};

export const validateGitDiscoveredPathItem =
  ({
    requireFile = false,
    discoveredPaths,
    discoveryReady,
    label,
  }: {
    requireFile?: boolean;
    discoveredPaths: string[];
    discoveryReady: boolean;
    label: string;
  }) =>
  (path: string) => {
    const syntaxError = validateGitPathItem({ requireFile })(path);
    if (syntaxError) return syntaxError;

    return validateDiscoveredPath(path, discoveredPaths, discoveryReady, label);
  };

export const GitBranchField = ({
  repoId,
  value,
  disabled,
  refs,
  onChange,
}: {
  repoId?: string | null;
  value?: string | null;
  disabled?: boolean;
  refs: Array<{ branch: string; resolvedCommitSha?: string | null; lastError?: string | null }>;
  onChange: (branch: string) => void;
}) => {
  const options = useMemo(() => {
    const known = new Map<string, string>();
    refs.forEach((ref) => known.set(ref.branch, ref.branch));
    if (value && !known.has(value)) known.set(value, value);
    return [...known.values()].map((branch) => ({
      value: branch,
      label: (
        <span className="flex min-w-0 items-center gap-2">
          <GitBranch className="size-3.5 text-muted-foreground" />
          <span className="truncate">{branch}</span>
          {refs.find((ref) => ref.branch === branch)?.resolvedCommitSha ? (
            <span className="font-mono text-xs text-muted-foreground">
              {shortSha(refs.find((ref) => ref.branch === branch)?.resolvedCommitSha)}
            </span>
          ) : null}
        </span>
      ),
    }));
  }, [refs, value]);

  if (!repoId || options.length === 0) {
    return (
      <div className="flex flex-col gap-2">
        <FieldInput value={value!} onChange={onChange} disabled={disabled} placeholder="e.g. main" />
        <p className="text-xs text-muted-foreground">
          Select and sync a repository to populate branch refs. You can still type a branch manually.
        </p>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-2">
      <FieldSelect
        value={value ?? undefined}
        onChange={onChange}
        options={options}
        disabled={disabled}
        placeholder="Select branch"
      />
      {refs.find((ref) => ref.branch === value)?.lastError ? (
        <p className="text-xs text-destructive">{refs.find((ref) => ref.branch === value)?.lastError}</p>
      ) : null}
    </div>
  );
};

export const GitSourceStateHint = ({
  currentCommitSha,
  latestCommitSha,
  pinnedCommitSha,
}: {
  currentCommitSha?: string | null;
  latestCommitSha?: string | null;
  pinnedCommitSha?: string | null;
}) => (
  <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
    <Badge variant="outline" className="rounded-sm font-mono">
      current {shortSha(currentCommitSha)}
    </Badge>
    <Badge variant="outline" className="rounded-sm font-mono">
      latest {shortSha(latestCommitSha)}
    </Badge>
    {pinnedCommitSha ? (
      <Badge variant="secondary" className="rounded-sm font-mono">
        pinned {shortSha(pinnedCommitSha)}
      </Badge>
    ) : null}
    {currentCommitSha && latestCommitSha && currentCommitSha !== latestCommitSha ? (
      <span>Remote branch has a newer synced commit.</span>
    ) : null}
  </div>
);

export const GitDiscoveredPathsField = ({
  canDiscover,
  discoveredPaths,
  discoveryReady,
  discovering,
  discoveryError,
  disabled,
  title,
  unavailableMessage,
  emptyMessage,
  helperText,
  requiredMessage,
  completionItemDetail,
  validateItem,
  value,
  onRefresh,
  onChange,
}: {
  canDiscover: boolean;
  discoveredPaths: string[];
  discoveryReady: boolean;
  discovering: boolean;
  discoveryError?: Error | null;
  disabled?: boolean;
  title: string;
  unavailableMessage: string;
  emptyMessage: string;
  helperText: string;
  requiredMessage?: string;
  completionItemDetail: string;
  validateItem: (path: string) => string | null;
  value?: string[] | null;
  onRefresh: () => void;
  onChange: (paths: string[] | undefined) => void;
}) => {
  const [open, setOpen] = useState(false);
  const copyPath = async (path: string) => {
    await navigator.clipboard.writeText(path);
    toast.success(`Copied "${path}" to clipboard`);
    setOpen(false);
  };

  return (
    <div className="flex flex-col gap-2">
      <div className="flex items-center justify-start">
        <Popover
          open={open}
          onOpenChange={(nextOpen) => {
            setOpen(nextOpen);
            if (nextOpen && canDiscover && !discovering) {
              onRefresh();
            }
          }}>
          <PopoverTrigger asChild>
            <Button
              type="button"
              variant="outline"
              className="ml-2 rounded-none font-normal"
              disabled={!canDiscover || discovering}
              title={canDiscover ? title : unavailableMessage}>
              {discovering ? (
                <Loader2 className="size-4 animate-spin" />
              ) : (
                <Search className="size-3.5 text-muted-foreground" />
              )}
              <span className="text-xs">Discover Paths</span>
            </Button>
          </PopoverTrigger>
          <PopoverContent align="start" className="w-80 p-1">
            {!canDiscover ? <p className="px-2 py-2 text-sm text-muted-foreground">{unavailableMessage}</p> : null}

            {discoveryError ? <p className="px-2 py-2 text-sm text-destructive">{discoveryError.message}</p> : null}

            {discoveredPaths.length > 0 ? (
              <div className="max-h-72 overflow-y-auto">
                {discoveredPaths.map((path) => (
                  <button
                    key={path}
                    type="button"
                    disabled={disabled}
                    onClick={() => copyPath(path)}
                    className="flex w-full items-center justify-between gap-2 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-accent disabled:pointer-events-none disabled:opacity-60">
                    <span className="truncate font-mono text-xs">{path}</span>
                  </button>
                ))}
              </div>
            ) : discoveryReady ? (
              <p className="px-2 py-2 text-sm text-muted-foreground">{emptyMessage}</p>
            ) : !discovering ? (
              <p className="px-2 py-2 text-sm text-muted-foreground">Open search to scan the selected branch.</p>
            ) : null}
          </PopoverContent>
        </Popover>
      </div>

      <MonacoToArrayEditor
        className={formEditorClass}
        value={value!}
        helperText={helperText}
        language="string_list"
        unique
        duplicateMessage={duplicatePathMessage}
        requiredMessage={requiredMessage}
        validateItem={validateItem}
        completionItems={discoveredPaths}
        completionItemDetail={completionItemDetail}
        onChange={onChange}
      />
    </div>
  );
};
