import { useId, useMemo, useState } from 'react';
import { FolderOpen, Plus, RefreshCw, Trash2 } from 'lucide-react';
import {
  PlatformConnectorType,
  PlatformStatus,
  PlatformType,
  type HostDirectoryInput,
  type HostRootView,
  type PlatformView,
} from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { StateBadge } from '@/components/custom/state-badge';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { useMutate, useRead } from '@/lib/hooks';
import { requestErrorMessage, requestErrorStatus } from '@/lib/request-error';

const noRoots: HostRootView[] = [];

export function useHostDirectories(platform?: PlatformView, importing = false) {
  const descriptor = platform?.platformDescriptor;
  const supported =
    platform?.type === PlatformType.Docker &&
    (descriptor?.$type !== 'Docker' || !descriptor.osType || descriptor.osType.toLowerCase() === 'linux') &&
    [PlatformConnectorType.Local, PlatformConnectorType.Agent, PlatformConnectorType.EdgeAgent].includes(
      platform.connectorType,
    );
  const offline = platform?.status === PlatformStatus.Offline;
  const { data, error, isError, isFetching, refetch } = useRead(
    'getHostStackRoots',
    { platformId: platform?.id ?? '' },
    {
      enabled: supported && !offline,
      retry: false,
      gcTime: 0,
      refetchOnMount: 'always',
      meta: { suppressErrorToast: true },
    },
  );
  return useMemo(() => {
    const executor =
      platform?.connectorType === PlatformConnectorType.Local
        ? 'Core'
        : platform?.connectorType === PlatformConnectorType.EdgeAgent
          ? 'Edge Agent'
          : 'Direct Agent';
    // Never use a previous successful response after a rejected permission refresh.
    const listing = supported && !offline && !isError ? data?.data : undefined;
    const roots = listing?.roots ?? noRoots;
    const requiresSecureConnection = listing?.requiresSecureConnection;
    const canConfigure = !!listing?.canManageDirectories && !requiresSecureConnection;
    const managed = canConfigure ? (listing?.managedDirectories ?? []) : [];
    const eligible = requiresSecureConnection
      ? noRoots
      : roots.filter((root) => root.canLink && (!importing || root.canImport));
    const status = requestErrorStatus(error);
    const problem = (error as { error?: { type?: string; title?: string } } | null)?.error;
    const issue = () => {
      if (!supported)
        return { title: 'Unsupported platform', detail: 'Host files require a Linux Docker Standalone platform.' };
      if (offline)
        return {
          title: executor === 'Core' ? 'Platform offline' : 'Agent offline',
          detail: 'Reconnect the platform to check its directories.',
        };
      if (requiresSecureConnection || (isError && status === 403 && problem?.type === 'secure_connection_required'))
        return {
          title: requiresSecureConnection ? 'Connect locally or use HTTPS to link files' : 'Secure connection required',
          detail: 'Open Citadel on localhost or use HTTPS. If Core runs in Docker, publish its port on localhost only.',
        };
      if (isError && status === 403 && problem?.type === 'about:blank' && problem.title === 'Invalid origin')
        return { title: 'Untrusted browser origin', detail: 'Open Citadel using its configured public URL.' };
      if (isError && status === 403)
        return {
          title: 'Insufficient permissions',
          detail: 'Ask an administrator for Host source access and Stack creation rights.',
        };
      if (isError && status === 409) return { title: 'Host sources unavailable', detail: requestErrorMessage(error) };
      if (isError)
        return {
          title: 'Discovery unavailable',
          detail: 'Citadel could not check the directories. Try again when the connection is available.',
        };
      if (!data) return { title: 'Checking host directories…', detail: '' };
      if (!roots.length)
        return {
          title: 'Setup required',
          detail: canConfigure ? '' : 'Ask an administrator to add the parent directory of your Compose projects.',
        };
      if (!roots.some((root) => root.canLink))
        return {
          title: 'Insufficient permissions',
          detail: 'You can discover directories. Linking requires Platform Write and Manage Host Stack Sources.',
        };
      if (!eligible.length)
        return {
          title: 'Import unavailable',
          detail: 'Importing running projects requires a supported Docker Compose plugin on the executor.',
        };
      return undefined;
    };
    return {
      platformId: platform?.id,
      executor,
      supported,
      roots,
      eligible,
      issue: issue(),
      isFetching,
      refetch,
      canRetry: supported && !offline && Boolean(data || isError),
      canConfigure,
      managed,
      diagnostic: supported && !offline && isError && status === 409,
    };
  }, [platform?.id, platform?.connectorType, supported, offline, importing, data, error, isError, isFetching, refetch]);
}

type Discovery = ReturnType<typeof useHostDirectories>;

const setupGuide = 'https://docs.citadelplane.com/resources/stacks/host/#enable-a-source-root';

function DirectoryPanel({ discovery }: { discovery: Discovery }) {
  const { platformId, executor, issue, roots, managed, canRetry, canConfigure, isFetching, refetch, diagnostic } =
    discovery;
  const field = useId();
  const [directory, setDirectory] = useState('');
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const { savePrivate } = useMutate('changeHostStackDirectory', { meta: { suppressErrorToast: true } });
  const path = directory.replace(/\/+$/, '');
  const unavailable = managed.filter((d) => !roots.some((r) => r.id === d.rootId));
  const firstDirectory = canConfigure && !roots.length && !managed.length;

  async function change(input: HostDirectoryInput) {
    if (!platformId || !canConfigure || saving || isFetching) return;
    setSaving(true);
    setError('');
    try {
      await savePrivate({ platformId, data: input });
      setDirectory('');
      await refetch();
    } catch (reason) {
      if (requestErrorStatus(reason) === 403) await refetch();
      setError(requestErrorMessage(reason));
    } finally {
      setSaving(false);
    }
  }

  const setup = (
    <div className="min-w-0 space-y-2 text-sm">
      <label htmlFor={field} className="font-medium">
        Parent directory on the Docker host
      </label>
      <p className="text-muted-foreground wrap-anywhere" id={field + '-help'}>
        For <code>/opt/apps/web/compose.yml</code>, enter <code>/opt/apps</code>. Citadel gets read-only access to the
        projects in this directory.
      </p>
      <div className="flex max-w-2xl flex-wrap items-center gap-2">
        <Input
          id={field}
          className="h-(--control-height) min-w-0 flex-[1_1_16rem] bg-background font-mono"
          autoComplete="off"
          spellCheck={false}
          placeholder="/opt/apps"
          value={directory}
          disabled={saving}
          aria-describedby={field + '-help'}
          onChange={(event) => {
            setDirectory(event.target.value);
            setError('');
          }}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
              event.preventDefault();
              if (path) void change({ action: 'Add', path });
            }
          }}
        />
        <Button
          type="button"
          size="sm"
          disabled={!path || saving || isFetching}
          onClick={() => void change({ action: 'Add', path })}>
          <Plus /> {saving ? 'Saving…' : 'Add directory'}
        </Button>
      </div>
      <a
        className="inline-block text-xs text-muted-foreground underline underline-offset-2 hover:text-foreground"
        href={setupGuide}
        target="_blank"
        rel="noreferrer">
        Bind mounts and editing
      </a>
    </div>
  );

  function remove(id: string, root: string) {
    return (
      <ActionWithDialog
        name={root}
        title="Remove directory"
        icon={<Trash2 />}
        variant="destructive"
        targetClassName="w-fit max-w-none flex-none"
        disabled={saving || isFetching}
        description="This stops discovery in the directory. All files and workloads stay on the host."
        onClick={() => change({ action: 'Remove', id })}
      />
    );
  }

  return (
    <section className="min-w-0 overflow-hidden rounded-md border bg-sidebar" aria-label="Host Compose directories">
      <div className="flex flex-wrap items-center justify-between gap-2 px-4 py-3">
        <h2 className="flex items-center gap-2 text-sm font-semibold">
          <FolderOpen className="size-4 text-muted-foreground" />
          Host Compose directories
        </h2>
        {canRetry && !firstDirectory && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={isFetching || saving}
            onClick={() => void refetch()}>
            <RefreshCw className="size-3.5" />
            {isFetching ? 'Checking…' : diagnostic ? 'Retry Host discovery' : 'Check again'}
          </Button>
        )}
      </div>
      {issue && !firstDirectory && (roots.length > 0 || !unavailable.length) && (
        <div role="status" className="space-y-1 px-4 pb-3 text-sm wrap-anywhere">
          <p className="font-medium">{issue.title}</p>
          {issue.detail && <p className="text-muted-foreground">{issue.detail}</p>}
        </div>
      )}
      {(roots.length > 0 || unavailable.length > 0) && (
        <ul className="divide-y border-t">
          {unavailable.map((d) => (
            <li key={d.id} className="flex flex-wrap items-center gap-3 px-4 py-3 text-sm">
              <code className="min-w-0 flex-1 break-all">
                {d.rootId} · {d.path}
              </code>
              <StateBadge value="Unavailable" tone="warning" />
              {remove(d.id, d.rootId)}
            </li>
          ))}
          {roots.map((root) => {
            const approval = managed.find((d) => d.rootId === root.id);
            return (
              <li key={root.id} className="flex flex-wrap items-center gap-3 px-4 py-3 text-sm">
                <code className="min-w-0 flex-[1_1_8rem] break-all">
                  {root.id}
                  {approval && ` · ${approval.path}`}
                </code>
                <span className="text-muted-foreground">{root.writable ? 'Read/write' : 'Read-only'}</span>
                <StateBadge
                  value={root.canRender ? 'Available' : 'Files only'}
                  tone={root.canRender ? 'success' : 'warning'}
                />
                {approval && remove(approval.id, root.id)}
              </li>
            );
          })}
        </ul>
      )}
      {roots.some((root) => root.canLink && !root.canRender && !root.requiresSecureConnection) && (
        <p className="border-t px-4 py-3 text-sm text-muted-foreground">
          You can link and monitor files. Install the supported Docker Compose plugin on {executor} to import, edit or
          deploy.
        </p>
      )}
      {firstDirectory && <div className="px-4 pb-4">{setup}</div>}
      {canConfigure && !firstDirectory && roots.length + unavailable.length < 32 && (
        <details className="border-t px-4 py-3 text-sm">
          <summary className="cursor-pointer font-medium">Add another directory</summary>
          <div className="mt-3">{setup}</div>
        </details>
      )}
      {error && canConfigure && (
        <p role="alert" className="px-4 pb-3 text-sm text-status-danger-foreground">
          {error}
        </p>
      )}
      {diagnostic && (
        <a href={setupGuide} target="_blank" rel="noreferrer" className="block px-4 pb-3 text-sm underline">
          Check directory setup
        </a>
      )}
    </section>
  );
}

export function HostDirectoriesPanel({ discovery }: { discovery: Discovery }) {
  return <DirectoryPanel key={discovery.platformId} discovery={discovery} />;
}

export function PlatformHostDirectories({ platform }: { platform: PlatformView }) {
  const discovery = useHostDirectories(platform);
  return discovery.supported ? <HostDirectoriesPanel discovery={discovery} /> : null;
}
