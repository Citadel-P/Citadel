import type { GitRepositoryRefView } from '@/api/generated/api.types';
import { useRead } from '@/lib/hooks';
import { FieldInput, FieldSelect } from '@/components/custom/form-builder';
import { useState, useMemo } from 'react';
import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { Check, GitBranch, Loader2, Plus, Search } from 'lucide-react';
import type { editor as Monaco } from 'monaco-editor';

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

const EMPTY_REFS: GitRepositoryRefView[] = [];

export function useStackGitRevision(
  repoId?: string | null,
  branch?: string | null,
  pin?: string | null,
  enabled = true,
) {
  const { data } = useRead('getGitRepositoryRefs', { id: repoId ?? '' }, { enabled: enabled && !!repoId });
  const refs = data?.data.refs ?? EMPTY_REFS;
  const selected = pin || refs.find((ref) => ref.branch === branch)?.resolvedCommitSha;
  return { refs, commit: selected && isFullCommitSha(selected) ? selected : undefined };
}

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
    const known = new Map(refs.map((ref) => [ref.branch, ref.resolvedCommitSha]));
    if (value && !known.has(value)) known.set(value, undefined);
    return [...known].map(([branch, sha]) => ({
      value: branch,
      label: (
        <span className="flex min-w-0 items-center gap-2">
          <GitBranch className="size-3.5 shrink-0 text-muted-foreground" />
          <span className="truncate" title={branch}>
            {branch}
          </span>
          {sha && (
            <span className="shrink-0 font-mono text-xs text-muted-foreground" title={sha}>
              {shortSha(sha)}
            </span>
          )}
        </span>
      ),
    }));
  }, [refs, value]);

  if (!repoId || refs.length === 0) {
    return (
      <div className="flex flex-col gap-2">
        <FieldInput value={value!} onChange={onChange} disabled={disabled} placeholder="e.g. main" />
        {repoId && (
          <p className="text-xs text-muted-foreground">Type a branch or sync the repository to list branches.</p>
        )}
      </div>
    );
  }

  const error = refs.find((ref) => ref.branch === value)?.lastError;
  return (
    <div className="flex flex-col gap-2">
      <FieldSelect
        value={value ?? undefined}
        onChange={onChange}
        options={options}
        disabled={disabled}
        placeholder="Select branch"
      />
      {error && <p className="text-xs text-destructive">{error}</p>}
    </div>
  );
};

export const GitPathDiscovery = ({
  editor,
  canDiscover,
  discoveredPaths,
  discoveryReady,
  discovering,
  discoveryError,
  disabled,
  title,
  emptyMessage,
  onRefresh,
}: {
  editor?: Monaco.IStandaloneCodeEditor;
  canDiscover: boolean;
  discoveredPaths: string[];
  discoveryReady: boolean;
  discovering: boolean;
  discoveryError?: Error | null;
  disabled?: boolean;
  title: string;
  emptyMessage: string;
  onRefresh: () => void;
}) => {
  const [open, setOpen] = useState(false);
  const lines = open ? editor?.getModel()?.getLinesContent() : undefined;
  const selected = new Set(lines?.map((line) => normalizeGitPath(line).toLowerCase()));

  const addPath = (path: string) => {
    const model = editor?.getModel();
    if (!editor || !model || disabled || !canDiscover) return;
    const range = model.getFullModelRange().collapseToEnd();
    const text = range.startColumn === 1 ? path : '\n' + path;
    // Use a single editor edit so comments, blank lines and undo history survive.
    editor.pushUndoStop();
    editor.executeEdits('citadel.gitPath', [{ range, text }]);
    editor.pushUndoStop();
    const end = model.getFullModelRange().getEndPosition();
    editor.setPosition(end);
    editor.revealPositionInCenterIfOutsideViewport(end);
    setOpen(false);
  };

  return (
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
          variant="ghost"
          size="sm"
          className="h-6 gap-1 px-1.5 text-xs text-primary"
          disabled={disabled || !editor || !canDiscover || discovering}
          aria-label={title}
          title={canDiscover ? title : 'Select a repository and branch first.'}>
          {discovering ? (
            <Loader2 className="size-4 animate-spin" />
          ) : (
            <Search className="size-3.5 text-muted-foreground" />
          )}
          Discover Paths
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-80 max-w-[calc(100vw-2rem)] p-1">
        {discoveryError ? <p className="px-2 py-2 text-sm text-destructive">{discoveryError.message}</p> : null}

        {discoveredPaths.length > 0 ? (
          <div className="max-h-72 overflow-y-auto">
            {discoveredPaths.map((path) => {
              const added = selected.has(path.toLowerCase());
              // The line editor treats # as a comment and line breaks as separate files.
              const unsupported = path.startsWith('#') || /[\r\n]/.test(path);
              return (
                <button
                  key={path}
                  type="button"
                  aria-label={`${added ? 'Added' : 'Add'} ${path}`}
                  disabled={added || unsupported || disabled || !canDiscover}
                  title={unsupported ? 'This path cannot be entered as a single file.' : path}
                  onClick={() => addPath(path)}
                  className="flex w-full items-center justify-between gap-2 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-accent disabled:pointer-events-none disabled:opacity-60">
                  <span className="truncate font-mono text-xs">{path}</span>
                  {added ? (
                    <Check className="size-3.5 shrink-0" />
                  ) : (
                    <Plus className="size-3.5 shrink-0 text-muted-foreground" />
                  )}
                </button>
              );
            })}
          </div>
        ) : discoveryReady ? (
          <p className="px-2 py-2 text-sm text-muted-foreground">{emptyMessage}</p>
        ) : discovering ? (
          <p className="px-2 py-2 text-sm text-muted-foreground">Looking for files…</p>
        ) : null}
      </PopoverContent>
    </Popover>
  );
};
