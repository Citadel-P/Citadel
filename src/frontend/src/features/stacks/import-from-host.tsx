import { useContext, useEffect, useRef, useState } from 'react';
import { FolderInput, LoaderCircle } from 'lucide-react';
import type { HostImportInput, HostImportRequest, HostImportStreamItem, PlatformView } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { useResourcePlatformFilter } from '@/features/platforms/platform-filter';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { useMutate, useRead, useStreamProgress } from '@/lib/hooks';
import { requestErrorMessage, requestErrorStatus } from '@/lib/request-error';
import { canSelectHostPlatform } from './host-platforms';
import { ImportDialog, type ImportRow } from './import-dialog';

type Project = ImportRow & { input?: HostImportInput };

function groupProjects(paths: string[]): Project[] {
  const groups = new Map<string, string[]>();
  for (const path of paths) {
    const split = path.lastIndexOf('/');
    const directory = path.slice(0, split);
    const files = groups.get(directory) ?? [];
    files.push(path.slice(split + 1));
    groups.set(directory, files);
  }
  return Array.from(groups, ([directory, files]) => {
    const project = directory.split('/').at(-1)!;
    const base = files.filter((file) => !file.includes('.override.'));
    const overrides = files.filter((file) => file.includes('.override.'));
    if (base.length !== 1 || overrides.length > 1) {
      return {
        directory,
        project,
        composePaths: files,
        status: 'Conflict',
        detail: 'Choose the Compose files and their order individually in Add Stack.',
      };
    }
    return { directory, project, composePaths: [...base, ...overrides], status: 'Checking' };
  });
}

function flagDuplicates(rows: Project[]): Project[] {
  const seen = new Set<string>();
  const duplicates = new Set<string>();
  for (const { project, input } of rows) {
    if (!input) continue;
    if (seen.has(project)) duplicates.add(project);
    seen.add(project);
  }
  return rows.map((row) =>
    row.input && duplicates.has(row.project)
      ? {
          ...row,
          input: undefined,
          status: 'Conflict',
          detail: 'Multiple directories use this project name. Review the correct project in Add Stack.',
        }
      : row,
  );
}

export function ImportFromHost() {
  const [selection, setSelection] = useState({ platformId: '', generation: 0 });
  const inventory = useContext(PlatformInventoryContext);
  const { data: profile, error } = useRead('getCurrentProfile');
  const auth = profile?.data.authorization;
  const { data } = useRead('listPlatforms', undefined, {
    enabled: !!auth?.canCreateHostStack && !inventory?.platformsLive,
  });
  const available = inventory?.platformsLive ? inventory.platforms : (data?.data.platforms ?? inventory?.platforms);
  const platforms = (available ?? []).filter((p) => canSelectHostPlatform(p, !!auth?.isAdministrator));
  // Only loss of the selected Platform should discard a private scan or progress stream.
  if (selection.platformId && !platforms.some((p) => p.id === selection.platformId)) {
    setSelection({ platformId: '', generation: selection.generation + 1 });
    return null;
  }
  if (
    error ||
    !profile ||
    !auth?.canCreateHostStack ||
    profile.data.authentication?.isSharedAccount ||
    !platforms.length
  )
    return null;
  return (
    <Importer
      key={`${profile.data.id}:${auth.isAdministrator}:${selection.generation}`}
      platforms={platforms}
      admin={auth.isAdministrator}
      platformId={selection.platformId}
      setPlatformId={(platformId) => setSelection({ ...selection, platformId })}
    />
  );
}

function Importer({
  platforms,
  admin,
  platformId,
  setPlatformId,
}: {
  platforms: PlatformView[];
  admin: boolean;
  platformId: string;
  setPlatformId: (id: string) => void;
}) {
  const { selectedPlatformId } = useResourcePlatformFilter();
  const [open, setOpen] = useState(false);
  const [rows, setRows] = useState<Project[]>([]);
  const [directories, setDirectories] = useState<string[]>([]);
  const [notice, setNotice] = useState<string>();
  const [error, setError] = useState<string>();
  const [scanning, setScanning] = useState(false);
  const [phase, setPhase] = useState<'selection' | 'importing' | 'results'>('selection');
  const scan = useRef<AbortController | null>(null);
  const active = useRef<HostImportInput[]>([]);
  const { savePrivate: discover } = useMutate('hostStackFiles', { meta: { suppressErrorToast: true } });
  const { savePrivate: review } = useMutate('reviewHostImport', { meta: { suppressErrorToast: true } });
  const stream = useStreamProgress<HostImportRequest, HostImportStreamItem>({
    endpoint: 'api/v1/stacks/import-host',
    request: null,
    suppressErrorToast: true,
    errorMessageDefault: 'Could not import Stacks.',
    onStatus(item) {
      const current = active.current[item.index];
      const status = item.status;
      if (
        !current ||
        (status !== 'Importing' && status !== 'Imported' && status !== 'Failed' && status !== 'Unconfirmed')
      )
        return;
      setRows((previous) =>
        previous.map((row) =>
          row.input === current
            ? {
                ...row,
                status,
                stackId: item.stackId ?? undefined,
                detail: item.detail ?? undefined,
                retryable: item.retryable,
              }
            : row,
        ),
      );
    },
  });

  useEffect(() => () => scan.current?.abort(), []);
  async function rescan(id: string) {
    scan.current?.abort();
    const controller = new AbortController();
    scan.current = controller;
    const signal = controller.signal;
    setPlatformId(id);
    setError(undefined);
    setNotice(undefined);
    setDirectories([]);
    setRows([]);
    setScanning(!!id);
    if (!id) return;
    try {
      const { data } = await discover({ platformId: id, data: { action: 'Discover' }, params: { signal } });
      if (signal.aborted) return;
      setDirectories(data.projectDirectories ?? []);
      if (data.discoveryConfigured === false) {
        setNotice(
          admin
            ? 'Configure CITADEL_STACK_HOST_ROOTS on Core or the Agent to discover Compose projects.'
            : 'Ask an administrator to configure Host directories on this Platform.',
        );
        return;
      }
      setNotice(data.problem ?? undefined);
      const projects = groupProjects(data.projects);
      setRows([...projects]);
      // Bound native Compose previews, including when a root contains hundreds of projects.
      let next = 0;
      const inspect = async () => {
        while (!signal.aborted && next < projects.length) {
          const index = next++;
          const row = projects[index];
          if (row.status !== 'Checking') continue;
          const { directory, composePaths } = row;
          let checked: Project;
          try {
            const { data: result } = await review({
              platformId: id,
              data: { directory, composePaths },
              params: { signal },
            });
            const { project, services, containers, revision, previewFingerprint, status } = result;
            const eligible =
              revision && project && ((status === 'Ready' && previewFingerprint) || status === 'Files only');
            checked = {
              ...row,
              project: project || row.project,
              services: status === 'Invalid file' && !services ? undefined : services,
              containers:
                containers?.length || status === 'Files only' || status === 'Already managed' ? containers : undefined,
              status:
                status === 'Already managed' ||
                status === 'Review files' ||
                status === 'Conflict' ||
                (eligible && (status === 'Ready' || status === 'Files only'))
                  ? status
                  : 'Invalid file',
              detail: result.detail ?? undefined,
              input: eligible ? { directory, composePaths, project, revision, previewFingerprint } : undefined,
            };
          } catch (reason) {
            if (signal.aborted) return;
            const status = requestErrorStatus(reason);
            if (status === 401 || status === 403 || status === 429 || !status) throw reason;
            checked = {
              ...row,
              status: status === 409 ? 'Conflict' : status === 400 ? 'Invalid file' : 'Check failed',
              detail: requestErrorMessage(reason),
            };
          }
          if (signal.aborted) return;
          projects[index] = checked;
          setRows([...projects]);
        }
      };
      await Promise.all([inspect(), inspect()]);
      if (!signal.aborted) setRows(flagDuplicates(projects));
    } catch (reason) {
      if (signal.aborted) return;
      controller.abort();
      setRows([]);
      setDirectories([]);
      setNotice(undefined);
      setError(requestErrorMessage(reason));
    } finally {
      if (scan.current === controller) setScanning(false);
    }
  }

  async function run(selected: ImportRow[]) {
    if (active.current.length || scanning) return;
    const requested = new Set(selected.map((row) => row.directory));
    const projects = rows.flatMap((row) => (row.input && requested.has(row.directory) ? [row.input] : []));
    if (!projects.length || projects.length !== selected.length) return;
    active.current = projects;
    setNotice(undefined);
    setError(undefined);
    setPhase('importing');
    setRows(
      rows
        .filter((row) => phase === 'results' || requested.has(row.directory))
        .map((row) => (requested.has(row.directory) ? { ...row, status: 'Pending', detail: undefined } : row)),
    );
    let rejected: string | undefined;
    try {
      await stream.start({ platformId, projects });
    } catch (reason) {
      // Only a definitive rejection before admission means that no import started.
      const status = requestErrorStatus(reason);
      if (status && [400, 401, 403, 404, 409, 413, 422, 429].includes(status)) {
        rejected = requestErrorMessage(reason);
        setError(rejected);
      }
    }
    // A lost stream does not cancel Core's task. Never replay an unconfirmed import.
    active.current = [];
    setRows((previous) =>
      previous.map((row) =>
        row.status === 'Pending' || row.status === 'Importing'
          ? {
              ...row,
              status: rejected ? 'Failed' : 'Unconfirmed',
              retryable: false,
              detail: rejected ?? 'Result unconfirmed. Check Stacks before rescanning.',
            }
          : row,
      ),
    );
    setPhase('results');
  }

  function show() {
    setOpen(true);
    if (phase === 'selection')
      void rescan(
        platforms.find((p) => p.id === selectedPlatformId)?.id ?? (platforms.length === 1 ? platforms[0].id : ''),
      );
  }

  function close() {
    setOpen(false);
    if (phase === 'importing') return;
    scan.current?.abort();
    setRows([]);
    setPhase('selection');
  }

  return (
    <>
      <Button className="order-first" variant="outline" onClick={show}>
        {phase === 'importing' ? <LoaderCircle className="motion-safe:animate-spin" /> : <FolderInput />}
        {phase === 'selection' ? 'Import from host' : phase === 'importing' ? 'Importing Stacks…' : 'Import results'}
      </Button>
      <ImportDialog
        open={open}
        onClose={close}
        platforms={platforms}
        platformId={platformId}
        onPlatform={rescan}
        directories={directories}
        rows={rows}
        scanning={scanning}
        notice={notice}
        error={error}
        onRescan={() => rescan(platformId)}
        phase={phase}
        onImport={run}
        onRetry={run}
      />
    </>
  );
}
