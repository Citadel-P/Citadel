import { useMemo, useRef, useState } from 'react';
import { Check, Copy, FolderOpen, RefreshCw } from 'lucide-react';
import {
  PlatformConnectorType,
  PlatformStatus,
  PlatformType,
  type HostRootView,
  type PlatformView,
} from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { StateBadge } from '@/components/custom/state-badge';
import { useCopyToClipboard } from '@/hooks/useCopyToClipboard';
import { useRead } from '@/lib/hooks';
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
    const roots = supported && !offline && !isError && data ? data.data : noRoots;
    const requiresSecureConnection = roots.some((root) => root.requiresSecureConnection);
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
          detail: 'No host directories are configured. Allow a dedicated directory containing your Compose projects.',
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
      executor,
      supported,
      roots,
      eligible,
      issue: issue(),
      isFetching,
      refetch,
      canRetry: supported && !offline && Boolean(data || isError),
      canExplain: supported && !offline && (isError ? status === 409 : Boolean(data)),
      diagnostic: supported && !offline && isError && status === 409,
    };
  }, [platform?.connectorType, supported, offline, importing, data, error, isError, isFetching, refetch]);
}

type Discovery = ReturnType<typeof useHostDirectories>;

function SetupInstructions({ executor }: { executor: string }) {
  const [native, setNative] = useState(false);
  const [copied, copy] = useCopyToClipboard(2000);
  const snippet = useRef<HTMLElement>(null);
  const [manualCopy, setManualCopy] = useState(false);
  const config = JSON.stringify([
    { id: 'apps', hostPath: '/opt/stacks', executorPath: native ? '/opt/stacks' : '/host/opt/stacks', access: 'read' },
  ]);
  const example = native ? `export CITADEL_STACK_HOST_ROOTS='${config}'` : `CITADEL_STACK_HOST_ROOTS=${config}`;
  async function copyConfiguration() {
    const success = navigator.clipboard && (await copy(example));
    const code = snippet.current;
    if (!code || code.textContent !== example) return;
    setManualCopy(!success);
    if (!success) window.getSelection()?.selectAllChildren(code);
  }

  return (
    <details className="min-w-0 border-t px-4 py-3 text-sm">
      <summary className="cursor-pointer font-medium">View setup instructions</summary>
      <div className="mt-3 space-y-3">
        <p>
          Choose the parent directory of your projects. For example,{' '}
          <code className="break-all">/opt/stacks/photos/compose.yaml</code> appears as <strong>photos</strong> under{' '}
          <strong>apps</strong>.
        </p>
        <div className="flex flex-wrap gap-2" role="group" aria-label="Installation">
          {[false, true].map((value) => (
            <Button
              key={String(value)}
              type="button"
              size="sm"
              variant={native === value ? 'secondary' : 'outline'}
              aria-pressed={native === value}
              onClick={() => {
                setManualCopy(false);
                setNative(value);
              }}>
              {value ? 'Native' : 'Containerized'} {executor}
            </Button>
          ))}
        </div>
        <p>
          {native
            ? `Set the variable in the environment that starts ${executor}.`
            : `Add this line to the raw environment file for the ${executor} container. Keep the /:/host:ro mount.`}{' '}
          Replace <code>/opt/stacks</code> in both paths. Merge entries into the existing array if you already have
          directories.
        </p>
        <div className="flex min-w-0 items-start gap-2 rounded-md border bg-background p-2">
          <code ref={snippet} className="min-w-0 flex-1 break-all text-xs select-all">
            {example}
          </code>
          <Button
            type="button"
            size="sm"
            variant="outline"
            aria-label="Copy directory configuration"
            onClick={() => void copyConfiguration()}>
            {copied === example && !manualCopy ? <Check /> : <Copy />}
          </Button>
        </div>
        {manualCopy && (
          <p role="status">
            Automatic copying is unavailable. Use your browser’s Copy command to copy the configuration above.
          </p>
        )}
        <p className="text-muted-foreground">
          {native ? 'Restart' : 'Recreate'} {executor}, then check again. This example allows read-only discovery. Bind
          mounts need separate data grants.
        </p>
      </div>
    </details>
  );
}

export function HostDirectoriesPanel({ discovery }: { discovery: Discovery }) {
  const { executor, issue, roots, canRetry, canExplain, isFetching, refetch, diagnostic } = discovery;
  return (
    <section className="min-w-0 overflow-hidden rounded-md border bg-sidebar" aria-label="Host Compose directories">
      <div className="flex flex-wrap items-center justify-between gap-2 px-4 py-3">
        <h2 className="flex items-center gap-2 text-sm font-semibold">
          <FolderOpen className="size-4 text-muted-foreground" />
          Host Compose directories
        </h2>
        {canRetry && (
          <Button type="button" size="sm" variant="outline" disabled={isFetching} onClick={() => void refetch()}>
            <RefreshCw className="size-3.5" />
            {isFetching ? 'Checking…' : diagnostic ? 'Retry Host discovery' : 'Check again'}
          </Button>
        )}
      </div>
      {issue && (
        <div role="status" className="space-y-1 px-4 pb-3 text-sm wrap-anywhere">
          <p className="font-medium">{issue.title}</p>
          {issue.detail && <p className="text-muted-foreground">{issue.detail}</p>}
        </div>
      )}
      {roots.length > 0 && (
        <ul className="divide-y border-t">
          {roots.map((root) => (
            <li key={root.id} className="flex flex-wrap items-center gap-3 px-4 py-3 text-sm">
              <code className="min-w-0 flex-[1_1_8rem] break-all">{root.id}</code>
              <span className="text-muted-foreground">{root.writable ? 'Read/write' : 'Read-only'}</span>
              <StateBadge
                value={root.canRender ? 'Available' : 'Files only'}
                tone={root.canRender ? 'success' : 'warning'}
              />
            </li>
          ))}
        </ul>
      )}
      {roots.some((root) => root.canLink && !root.canRender && !root.requiresSecureConnection) && (
        <p className="border-t px-4 py-3 text-sm text-muted-foreground">
          You can link and monitor files. Install the supported Docker Compose plugin on {executor} to import, edit or
          deploy.
        </p>
      )}
      {canExplain && <SetupInstructions executor={executor} />}
    </section>
  );
}

export function PlatformHostDirectories({ platform }: { platform: PlatformView }) {
  const discovery = useHostDirectories(platform);
  return discovery.supported ? <HostDirectoriesPanel discovery={discovery} /> : null;
}
