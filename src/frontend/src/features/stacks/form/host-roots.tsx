import { useEffect, useMemo } from 'react';
import { RefreshCw } from 'lucide-react';
import {
  PlatformConnectorType,
  PlatformStatus,
  PlatformType,
  type HostRootView,
  type PlatformView,
} from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { AlertMessage } from '@/components/custom/alert-message';
import { useRead } from '@/lib/hooks';
import { canShowCachedResource, requestErrorMessage, requestErrorStatus } from '@/lib/request-error';

const noRoots: HostRootView[] = [];

export function supportsHostFiles(platform: PlatformView) {
  const descriptor = platform.platformDescriptor;
  return (
    platform.type === PlatformType.Docker &&
    (descriptor?.$type !== 'Docker' || !descriptor.osType || descriptor.osType.toLowerCase() === 'linux') &&
    [PlatformConnectorType.Local, PlatformConnectorType.Agent, PlatformConnectorType.EdgeAgent].includes(
      platform.connectorType,
    )
  );
}

export function useHostRoots(platform?: PlatformView, importing = false) {
  const supported = !!platform && supportsHostFiles(platform);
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
    const canLoadFile = !!listing?.canLoadFile && !requiresSecureConnection;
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
        return canLoadFile
          ? undefined
          : {
              title: 'No shared directories',
              detail: `Ask an administrator to configure CITADEL_STACK_HOST_ROOTS in the ${executor} environment file.`,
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
      supported,
      roots,
      eligible,
      issue: issue(),
      isFetching,
      refetch,
      canRetry: supported && !offline && Boolean(data || isError),
      canLoadFile,
      // An outage invalidates the preview, but says nothing about permission to keep the draft path.
      fileAccessDenied: !canLoadFile && (!supported || !!listing || !canShowCachedResource(error)),
      diagnostic: supported && !offline && isError && status === 409,
    };
  }, [platform?.connectorType, supported, offline, importing, data, error, isError, isFetching, refetch]);
}

type Discovery = ReturnType<typeof useHostRoots>;

const setupGuide = 'https://docs.citadelplane.com/resources/stacks/host/#enable-a-source-root';

export function HostRootsNotice({ discovery, clearPath }: { discovery: Discovery; clearPath?: () => void }) {
  const { issue, roots, canRetry, isFetching, refetch, diagnostic } = discovery;
  // Keep the draft during the initial permission check. A denial removes only the path.
  useEffect(() => {
    clearPath?.();
  }, [clearPath]);
  if (!issue) return null;
  return (
    <AlertMessage
      defaultExpanded
      type={diagnostic ? 'warning' : 'info'}
      title={issue.title}
      action={
        canRetry && (
          <>
            {diagnostic && (
              <a href={setupGuide} target="_blank" rel="noreferrer" className="underline">
                Check directory setup
              </a>
            )}
            <Button type="button" size="sm" variant="outline" disabled={isFetching} onClick={() => void refetch()}>
              <RefreshCw className="size-3.5" />
              {isFetching ? 'Checking…' : diagnostic ? 'Retry Host discovery' : 'Check again'}
            </Button>
          </>
        )
      }>
      {issue.detail && <p>{issue.detail}</p>}
      {roots.length > 0 && (
        <ul className="flex flex-wrap gap-2">
          {roots.map(({ id }) => (
            <li key={id}>
              <code>{id}</code>
            </li>
          ))}
        </ul>
      )}
    </AlertMessage>
  );
}
