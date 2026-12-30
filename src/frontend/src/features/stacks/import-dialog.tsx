import { useCallback, useId, useState } from 'react';
import { Link } from 'react-router';
import {
  ChevronRight,
  CircleCheck,
  CircleX,
  Clock,
  Files,
  Folder,
  FolderInput,
  Info,
  Link2,
  LoaderCircle,
  RefreshCw,
  Server,
  TriangleAlert,
} from 'lucide-react';
import type { PlatformView } from '@/api/generated/api.types';
import { AlertMessage } from '@/components/custom/alert-message';
import { PaginationControls, ResourceSelectorField, SelectField } from '@/components/custom/common';
import { SearchField } from '@/components/custom/search-field';
import { StateBadge } from '@/components/custom/state-badge';
import { StateIndicator } from '@/components/custom/state-indicator';
import { TaskProgress } from '@/components/custom/task-progress';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Label } from '@/components/ui/label';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { useIsMobile } from '@/hooks/use-mobile';
import { useFormDraftKey } from '@/lib/form-drafts';
import { capitalize, cn } from '@/lib/utils';

export type ImportRow = {
  directory: string;
  composePaths: string[];
  project: string;
  services?: number;
  containers?: string[];
  status: keyof typeof badges;
  detail?: string;
  stackId?: string;
  retryable?: boolean;
};

type Props = {
  open: boolean;
  onClose: () => void;
  platforms: PlatformView[];
  platformId: string;
  onPlatform: (id: string) => void;
  directories: string[];
  rows: ImportRow[];
  scanning: boolean;
  notice?: string;
  error?: string;
  onRescan: () => void;
  phase: 'selection' | 'importing' | 'results';
  onImport: (rows: ImportRow[]) => void;
  onRetry: (rows: ImportRow[]) => void;
};

const pageSizes = [10, 20, 50];
const pageSizeOptions = pageSizes.map((size) => ({ value: String(size), label: `${size} per page` }));
const eligible = (row: ImportRow) => row.status === 'Ready' || row.status === 'Files only';
const retryable = (row: ImportRow) => row.status === 'Failed' && row.retryable === true;

const badges = {
  Checking: ['Checking', LoaderCircle],
  Ready: ['Ready', CircleCheck],
  'Files only': ['Stopped', Files],
  'Already managed': ['Stopped', Link2],
  'Review files': ['Warning', Files],
  Conflict: ['Warning', TriangleAlert],
  'Invalid file': ['Invalid', CircleX],
  'Check failed': ['Failed', CircleX],
  Pending: ['Pending', Clock],
  Importing: ['Importing', LoaderCircle],
  Imported: ['Success', CircleCheck],
  Failed: ['Failed', CircleX],
  Unconfirmed: ['Warning', TriangleAlert],
} as const;

function ContainerSummary({ containers }: Pick<ImportRow, 'containers'>) {
  if (!containers?.length) return <span className="text-muted-foreground">{containers ? 'None' : 'Unknown'}</span>;
  const states = containers.map((item) => item.toLowerCase());
  const running = states.filter((state) => state === 'running').length;
  const state = states.every((s) => s === states[0]) ? states[0] : 'mixed';
  const label =
    state === 'mixed' ? `${running}/${states.length} running` : state === 'exited' ? 'Stopped' : capitalize(state);
  return (
    <span className="inline-flex items-center gap-1.5">
      <StateIndicator kind="container" value={state} className="mr-0" decorative />
      {label}
    </span>
  );
}

function ProjectRow({
  row,
  review,
  mobile,
  selecting,
  checked,
  onCheck,
  onRetry,
}: {
  row: ImportRow;
  review?: { platformId: string; scope: string };
  mobile: boolean;
  selecting: boolean;
  checked: boolean;
  onCheck: (checked: boolean) => void;
  onRetry?: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const [value, Icon] = badges[row.status];
  const badge = review ? (
    <Button asChild size="sm" variant="outline">
      <Link
        to="/stacks/add"
        title={row.detail}
        state={{
          hostReview: { ...review, project: row.project, directory: row.directory, composePaths: row.composePaths },
        }}>
        <Files />
        {row.detail?.startsWith('SOPS') ? 'Set up SOPS' : 'Review files'}
      </Link>
    </Button>
  ) : (
    <StateBadge
      value={value}
      label={row.status}
      indicator={<Icon aria-hidden className={Icon === LoaderCircle ? 'motion-safe:animate-spin' : undefined} />}
    />
  );
  const split = row.directory.lastIndexOf('/');
  return (
    <>
      <TableRow className={cn(row.status === 'Importing' && 'bg-primary/5 even:bg-primary/5 hover:bg-primary/10')}>
        {selecting && (
          <TableCell>
            <Checkbox
              aria-label={`Select ${row.project}`}
              disabled={!eligible(row)}
              checked={checked}
              onCheckedChange={(next) => onCheck(next === true)}
            />
          </TableCell>
        )}
        <TableCell className="max-sm:px-1">
          <div className="truncate font-medium max-sm:whitespace-normal max-sm:wrap-anywhere" title={row.project}>
            {row.stackId ? (
              <Link className="table-link" to={`/stacks/edit/${row.stackId}/`}>
                {row.project}
              </Link>
            ) : (
              row.project
            )}
          </div>
          <div className="flex font-mono text-xs text-muted-foreground" title={row.directory}>
            <span className="truncate">{row.directory.slice(0, split)}</span>
            <span className="max-w-3/4 shrink-0 truncate">{row.directory.slice(split)}</span>
          </div>
          {mobile && (
            <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs">
              {badge}
              <ContainerSummary containers={row.containers} />
            </div>
          )}
        </TableCell>
        {!mobile && (
          <>
            <TableCell>{row.services ?? '—'}</TableCell>
            <TableCell>
              <ContainerSummary containers={row.containers} />
            </TableCell>
            <TableCell>{badge}</TableCell>
          </>
        )}
        <TableCell className="px-0">
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            aria-expanded={expanded}
            aria-label={`Details for ${row.project}`}
            onClick={() => setExpanded(!expanded)}>
            <ChevronRight className={cn('text-muted-foreground', expanded && 'rotate-90')} />
          </Button>
        </TableCell>
      </TableRow>
      {expanded && (
        <TableRow>
          <TableCell
            colSpan={(selecting ? 1 : 0) + (mobile ? 2 : 5)}
            className="space-y-2 bg-muted/25 whitespace-normal wrap-anywhere">
            {row.detail && <div>{row.detail}</div>}
            {row.status === 'Files only' && (
              <div>This links the files as a new Stack without starting any containers.</div>
            )}
            {mobile && <div>Services · {row.services ?? '—'}</div>}
            <ul className="font-mono text-xs text-muted-foreground">
              {row.composePaths.map((file) => (
                <li key={file}>
                  {row.directory}/{file}
                </li>
              ))}
            </ul>
            {onRetry && (
              <Button type="button" size="sm" variant="outline" onClick={onRetry}>
                <RefreshCw />
                Retry
              </Button>
            )}
          </TableCell>
        </TableRow>
      )}
    </>
  );
}

export function ImportDialog(props: Props) {
  const [pageSize, setPageSize] = useState(pageSizes[0]);
  return (
    <Dialog open={props.open} onOpenChange={(open) => !open && props.onClose()}>
      <DialogContent scrollBody className="sm:max-w-[min(60rem,calc(100%-2rem))]">
        <ImportContent
          key={`${props.platformId}:${props.phase}`}
          {...props}
          pageSize={pageSize}
          onPageSizeChange={setPageSize}
        />
      </DialogContent>
    </Dialog>
  );
}

function ImportContent({
  platforms,
  platformId,
  onPlatform,
  directories,
  rows,
  scanning,
  notice,
  error,
  onRescan,
  phase,
  onClose,
  onImport,
  onRetry,
  pageSize,
  onPageSizeChange,
}: Props & { pageSize: number; onPageSizeChange: (size: number) => void }) {
  const id = useId();
  const mobile = useIsMobile();
  const scope = useFormDraftKey('stack:new');
  const selecting = phase === 'selection';
  const importing = phase === 'importing';
  const [directory, setDirectory] = useState('');
  const [search, setSearch] = useState('');
  const [showManaged, setShowManaged] = useState(false);
  const [page, setPage] = useState<number>();
  const [selection, setSelection] = useState(() => new Set<string>());
  const onSearch = useCallback((value: string) => {
    setSearch(value.trim().toLowerCase());
    setPage(1);
  }, []);
  const matches = rows.filter(
    (row) =>
      (!directory || row.directory === directory || row.directory.startsWith(directory + '/')) &&
      (!search ||
        row.project.toLowerCase().includes(search) ||
        row.composePaths.some((path) => (row.directory + '/' + path).toLowerCase().includes(search))),
  );
  const managedCount = selecting ? matches.filter((row) => row.status === 'Already managed').length : 0;
  const filtered =
    managedCount > 0 && !showManaged ? matches.filter((row) => row.status !== 'Already managed') : matches;
  const available = filtered.filter(eligible);
  const selected = rows.filter((row) => eligible(row) && selection.has(row.directory));
  const matchingSelected = available.filter((row) => selection.has(row.directory)).length;
  const toggle = (items: ImportRow[], enabled: boolean) => {
    setSelection((previous) => {
      const next = new Set(previous);
      for (const row of items) {
        if (enabled) next.add(row.directory);
        else next.delete(row.directory);
      }
      return next;
    });
  };

  const imported = rows.filter((row) => row.status === 'Imported').length;
  const failed = rows.filter((row) => row.status === 'Failed');
  const retry = failed.filter(retryable);
  const unconfirmed = rows.filter((row) => row.status === 'Unconfirmed').length;
  const completed = imported + failed.length + unconfirmed;
  const active = filtered.findIndex((row) => row.status === 'Importing');
  // Follow the active project only until the user chooses a page.
  const pages = Math.ceil(filtered.length / pageSize);
  const follow = active < 0 && importing ? completed : active;
  const current = Math.max(1, Math.min(pages, page ?? Math.floor(follow / pageSize) + 1));
  const start = (current - 1) * pageSize;
  const visible = filtered.slice(start, start + pageSize);
  const pageEligible = visible.filter(eligible);
  const pageSelected = pageEligible.filter((row) => selection.has(row.directory)).length;
  let emptyMessage = 'No matching projects.';
  if (!platformId) emptyMessage = 'Select a platform to find Compose projects.';
  else if (scanning) emptyMessage = 'Searching configured directories…';
  else if (!rows.length) emptyMessage = 'No Compose projects found in the configured directories.';
  else if (managedCount > 0)
    emptyMessage =
      managedCount === rows.length
        ? 'All discovered projects are already managed by Citadel.'
        : 'All matching projects are already managed by Citadel.';
  return (
    <>
      <DialogHeader>
        <DialogTitle icon={FolderInput}>
          {selecting ? 'Import Compose projects' : importing ? 'Importing Stacks' : 'Import results'}
        </DialogTitle>
        <DialogDescription>
          {selecting
            ? 'Select existing Compose projects on a host to manage them as Citadel Stacks.'
            : `${platforms.find((p) => p.id === platformId)?.name ?? 'Platform'} · Host files`}
        </DialogDescription>
      </DialogHeader>
      <DialogBody className="space-y-3">
        {selecting && (
          <>
            <div className="grid items-end gap-3 sm:grid-cols-[1fr_1.25fr_auto]">
              <div className="flex min-w-0 flex-col gap-1.5">
                <Label htmlFor={id}>Platform</Label>
                <ResourceSelectorField
                  id={id}
                  items={platforms}
                  selected={platformId}
                  placeholder="Select Platform"
                  allowClear={false}
                  getIcon={() => Server}
                  searchPlaceholder="Search platforms"
                  onSelect={(value) => {
                    if (value && value.id !== platformId) onPlatform(value.id);
                  }}
                />
              </div>
              <div className="flex min-w-0 flex-col gap-1.5">
                <Label htmlFor={id + '-directories'}>Project directories</Label>
                <ResourceSelectorField
                  id={id + '-directories'}
                  items={[
                    { id: 'all', name: 'All configured directories' },
                    ...directories.map((id) => ({ id, name: id })),
                  ]}
                  selected={directory || 'all'}
                  disabled={!directories.length}
                  allowClear={false}
                  getIcon={() => Folder}
                  searchPlaceholder="Search directories"
                  renderItem={(item) => <span className="wrap-anywhere">{item.name}</span>}
                  onSelect={(value) => {
                    setDirectory(value?.id === 'all' ? '' : (value?.id ?? ''));
                    setPage(1);
                  }}
                />
              </div>
              <Button
                variant="outline"
                disabled={!platformId || scanning}
                onClick={() => {
                  setSelection(new Set());
                  setDirectory('');
                  setPage(1);
                  onRescan();
                }}>
                <RefreshCw className={scanning ? 'motion-safe:animate-spin' : undefined} />
                {scanning ? 'Scanning…' : 'Rescan'}
              </Button>
            </div>
            <AlertMessage type="info" defaultExpanded>
              Citadel links host files without editing them, deploying services or restarting containers.
            </AlertMessage>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span>
                {filtered.length} {filtered.length === 1 ? 'project' : 'projects'}{' '}
                <span className="text-muted-foreground">· {available.length} eligible</span>
                {pages > 1 && matchingSelected < available.length && (
                  <Button variant="link" size="xs" disabled={scanning} onClick={() => toggle(available, true)}>
                    Select all {available.length} eligible
                  </Button>
                )}
              </span>
              {managedCount > 0 && (
                <Label className="flex cursor-pointer items-center gap-2 font-normal">
                  <Checkbox
                    checked={showManaged}
                    onCheckedChange={(checked) => {
                      setShowManaged(checked === true);
                      setPage(1);
                    }}
                  />
                  Show already managed ({managedCount})
                </Label>
              )}
              <div className="flex w-full flex-wrap items-center gap-2 sm:w-auto">
                <SearchField
                  className="mb-0 min-w-28 flex-1 sm:w-68 sm:flex-none"
                  ariaLabel="Search projects or paths"
                  placeholder={mobile ? 'Search…' : 'Search projects or paths…'}
                  onSearch={onSearch}
                />
                {filtered.length > pageSizes[0] && (
                  <SelectField
                    className="min-w-0"
                    aria-label="Rows per page"
                    placeholder="Rows per page"
                    allLabel="Rows per page"
                    selectableLabel={false}
                    value={String(pageSize)}
                    options={pageSizeOptions}
                    onChange={(size) => {
                      onPageSizeChange(Number(size));
                      setPage(1);
                    }}
                  />
                )}
              </div>
            </div>
          </>
        )}
        {importing && (
          <TaskProgress
            label={active >= 0 ? `Importing ${filtered[active].project}…` : 'Importing Stacks…'}
            percent={rows.length ? Math.floor((completed / rows.length) * 100) : undefined}>
            {completed} of {rows.length} completed
          </TaskProgress>
        )}
        {phase === 'results' && (
          <AlertMessage
            type={unconfirmed ? 'warning' : failed.length ? (imported ? 'warning' : 'error') : 'success'}
            title={
              `${imported} imported · ${failed.length} failed` + (unconfirmed ? ` · ${unconfirmed} unconfirmed` : '')
            }
            defaultExpanded>
            {unconfirmed
              ? 'Check Stacks and Activities before rescanning. Core may still be importing these projects.'
              : undefined}
          </AlertMessage>
        )}
        {notice && (
          <AlertMessage type="warning" defaultExpanded>
            {notice}
          </AlertMessage>
        )}
        {error && (
          <div role="alert">
            <AlertMessage type="error" defaultExpanded>
              {error}
            </AlertMessage>
          </div>
        )}
        {visible.length ? (
          <Table className="table-fixed" aria-label="Compose projects">
            <TableHeader>
              <TableRow>
                {selecting && (
                  <TableHead className="w-9">
                    <Checkbox
                      aria-label="Select all eligible projects on this page"
                      title="Select all eligible projects on this page"
                      disabled={!pageEligible.length || scanning}
                      checked={
                        pageSelected === 0 ? false : pageSelected === pageEligible.length ? true : 'indeterminate'
                      }
                      onCheckedChange={(next) => toggle(pageEligible, next === true)}
                    />
                  </TableHead>
                )}
                <TableHead className="max-sm:px-1">Compose project</TableHead>
                {!mobile && (
                  <>
                    <TableHead className="w-22">Services</TableHead>
                    <TableHead className="w-35">Containers</TableHead>
                    <TableHead className="w-42">Import status</TableHead>
                  </>
                )}
                <TableHead className="w-10">
                  <span className="sr-only">Details</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {visible.map((row) => (
                <ProjectRow
                  key={row.directory}
                  row={row}
                  review={selecting && scope && row.status === 'Review files' ? { platformId, scope } : undefined}
                  mobile={mobile}
                  selecting={selecting}
                  checked={eligible(row) && selection.has(row.directory)}
                  onCheck={(next) => toggle([row], next)}
                  onRetry={phase === 'results' && retryable(row) ? () => onRetry([row]) : undefined}
                />
              ))}
            </TableBody>
          </Table>
        ) : (
          !error &&
          (!notice || rows.length > 0) && (
            <div role="status" className="rounded-lg border px-3 py-8 text-center text-muted-foreground">
              {emptyMessage}
            </div>
          )
        )}
        <PaginationControls
          className="max-sm:[&_ul]:gap-0 max-sm:[&_a]:w-7 max-sm:[&_a]:px-0 max-sm:[&_span]:w-5"
          currentPage={current}
          totalPages={pages}
          onPageChange={setPage}
          ariaLabel="Compose project pages"
        />
      </DialogBody>
      <DialogFooter className="flex-row flex-wrap items-center justify-end">
        {selecting ? (
          <>
            <div className="mr-auto flex flex-wrap items-center gap-x-2 max-[375px]:basis-full">
              <span className="text-muted-foreground" aria-live="polite">
                {selected.length} selected
                {matchingSelected > pageSelected && ` · ${matchingSelected - pageSelected} on other pages`}
                {selected.length > matchingSelected && ` · ${selected.length - matchingSelected} hidden by filters`}
              </span>
              {selected.length > 0 && (
                <Button variant="link" size="xs" onClick={() => setSelection(new Set())}>
                  Clear selection
                </Button>
              )}
            </div>
            <div className="flex flex-wrap justify-end gap-2">
              <Button variant="outline" onClick={onClose}>
                Cancel
              </Button>
              <Button disabled={!selected.length || scanning || !!error} onClick={() => onImport(selected)}>
                <FolderInput />
                {selected.length
                  ? `Import ${selected.length} ${selected.length === 1 ? 'Stack' : 'Stacks'}`
                  : 'Import Stacks'}
              </Button>
            </div>
          </>
        ) : (
          <>
            <span className="mr-auto inline-flex items-center gap-2 text-xs text-muted-foreground">
              <Info className="size-4 shrink-0 text-status-info" />
              Host files and container states stay unchanged.
            </span>
            {phase === 'results' && retry.length > 0 && (
              <Button variant="outline" onClick={() => onRetry(retry)}>
                <RefreshCw />
                Retry failed
              </Button>
            )}
            <Button onClick={onClose}>{importing ? 'Run in background' : 'Done'}</Button>
          </>
        )}
      </DialogFooter>
    </>
  );
}
