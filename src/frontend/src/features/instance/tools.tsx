import { useLayoutEffect, useRef, useState, type ComponentType, type ReactNode } from 'react';
import {
  ChevronDown,
  Database,
  Download,
  ExternalLink,
  LoaderCircle,
  LockKeyhole,
  ShieldCheck,
  Terminal,
  Wrench,
} from 'lucide-react';
import type { SopsAvailabilityView } from '@/api/generated/api.types';
import { resources } from '@/api/generated/resources';
import { useApiClientContext } from '@/api/api-client-context';
import { useAuthContext } from '@/features/auth/auth-context';
import { useMutate, useRead } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';
import { requestErrorMessage, responseError } from '@/lib/request-error';
import { StateBadge } from '@/components/custom/state-badge';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';

export function useSopsAvailability(enabled: boolean) {
  return useRead('getSopsAvailability', undefined, { enabled, staleTime: 30_000 });
}

function useSopsInstaller(open: boolean, remove: boolean) {
  const availability = useSopsAvailability(open);
  const mutation = useMutate(remove ? 'removeSops' : 'installSops', { meta: { suppressErrorToast: true } });
  const { apiClient } = useApiClientContext();
  const { accessToken } = useAuthContext();

  async function change(file?: File) {
    try {
      if (remove || !file) {
        await mutation.mutateAsync({});
        return;
      }
      // The generated client JSON-encodes bodies. This endpoint accepts only raw bytes.
      const root = (apiClient.baseUrl ?? '').replace(/\/+$/, '');
      const { path, method } = resources.installOfflineSops;
      const response = await fetch(root + path, {
        method,
        credentials: 'include',
        redirect: 'error',
        headers: { Authorization: `Bearer ${accessToken}`, 'Content-Type': 'application/octet-stream' },
        body: file,
      });
      if (!response.ok) throw await responseError(response);
    } catch (cause) {
      // A file change may already be visible even when the final audit commit fails.
      await availability.refetch();
      throw cause;
    }
  }

  return {
    tool: availability.isError ? undefined : availability.data?.data,
    change,
    async check(changed: boolean) {
      // Never resume a credential form using a read that predates installation.
      const current = await availability.refetch({ throwOnError: true, cancelRefetch: changed });
      return current.data?.data.ready;
    },
  };
}

function installAction(tool?: SopsAvailabilityView) {
  if (!tool?.canManage) return;
  if (tool.state === 'Not installed') return 'Install';
  if (tool.state === 'Update available') return 'Update';
  if (tool.state === 'Damaged') return 'Reinstall';
}

type InstallProps = {
  onReady?: () => void;
  disabled?: boolean;
  children: ReactNode;
  remove?: boolean;
};

export function SopsInstallControl({ children, disabled, onReady, remove = false }: InstallProps) {
  const [open, setOpen] = useState(false);
  const { tool, change, check } = useSopsInstaller(open, remove);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [offline, setOffline] = useState<{ file?: File }>();
  const file = offline?.file;
  const trigger = useRef<HTMLButtonElement>(null);
  const mounted = useRef(false);
  useLayoutEffect(() => {
    mounted.current = !disabled;
    return () => {
      mounted.current = false;
    };
  }, [disabled]);

  const selectLocalFile = (enabled: boolean) => {
    setOffline(enabled ? {} : undefined);
    setError('');
  };

  const run = async (confirmed: boolean) => {
    if (busy || disabled || (confirmed && offline && !file)) return;
    setBusy(true);
    setError('');
    try {
      if (confirmed) {
        await change(file);
        setOffline(undefined);
      }
      const ready = await check(confirmed);
      if (!mounted.current) return;
      if (confirmed && remove && !ready) setOpen(false);
      else if (ready && !remove && (onReady || confirmed)) {
        setOpen(false);
        onReady?.();
      } else setOpen(true);
    } catch (cause) {
      setError(requestErrorMessage(cause));
      setOpen(true);
    } finally {
      setBusy(false);
    }
  };

  const action = installAction(tool);
  const canChange = remove ? tool?.canManage && tool.ready : !!action;
  const readyToContinue = !remove && tool?.ready && !canChange;
  const wrongSize = !!file && tool?.size != null && file.size !== tool.size;
  return (
    <>
      {children && (
        <Button
          ref={trigger}
          type="button"
          size="sm"
          variant={remove ? 'destructive-outline' : 'outline'}
          disabled={disabled || busy}
          onClick={() => {
            selectLocalFile(false);
            void run(false);
          }}>
          {busy && !open && <LoaderCircle aria-hidden className="animate-spin" />}
          {children}
        </Button>
      )}
      <Dialog
        open={open}
        onOpenChange={(next) => {
          if (!busy) setOpen(next);
        }}>
        <DialogContent
          showCloseButton={!busy}
          onCloseAutoFocus={(event) => {
            if (trigger.current?.isConnected) {
              event.preventDefault();
              trigger.current.focus();
            }
          }}>
          <DialogHeader>
            <DialogTitle>
              {!children
                ? 'SOPS status changed'
                : !tool
                  ? 'Check SOPS availability'
                  : readyToContinue
                    ? 'SOPS is ready'
                    : !tool.canManage
                      ? 'Ask an administrator to install SOPS'
                      : remove
                        ? 'Remove SOPS?'
                        : action
                          ? `${action} SOPS`
                          : 'SOPS unavailable'}
            </DialogTitle>
            <DialogDescription>
              {tool?.message ??
                (remove && tool?.canManage
                  ? 'Credentials, encrypted files and history stay in Citadel. Rolling back to an older release may require reinstalling SOPS.'
                  : 'Core uses SOPS to decrypt protected environment files. One installation serves all authorized users.')}
            </DialogDescription>
          </DialogHeader>
          {action && tool && !remove && (
            <>
              <div className="flex flex-col items-start justify-between gap-2 rounded-md border p-3 sm:flex-row sm:items-center">
                <div>
                  <p className="font-medium">
                    SOPS v{tool.approvedVersion} · Linux {tool.architecture}
                  </p>
                  {!offline && (
                    <p className="mt-1 text-xs text-muted-foreground">
                      Core will download and verify the release from GitHub.
                    </p>
                  )}
                </div>
                <a
                  className="inline-flex shrink-0 items-center gap-1 text-primary hover:underline"
                  target="_blank"
                  rel="noopener noreferrer"
                  href={`https://github.com/getsops/sops/releases/tag/v${tool.approvedVersion}`}>
                  Official release <ExternalLink className="size-3" />
                </a>
              </div>
              <Collapsible open={!!offline} onOpenChange={selectLocalFile} disabled={busy}>
                <CollapsibleTrigger asChild>
                  <Button type="button" variant="ghost" size="sm" className="group -ml-2 text-muted-foreground">
                    <ChevronDown aria-hidden className="size-4 group-data-[state=open]:rotate-180" />
                    Install from local file
                  </Button>
                </CollapsibleTrigger>
                <CollapsibleContent className="space-y-2 pt-2">
                  <label className="grid gap-1.5">
                    <span className="font-medium">Offline binary</span>
                    <Input
                      type="file"
                      disabled={busy}
                      onChange={(event) => setOffline({ file: event.target.files?.[0] })}
                    />
                    <span className="text-xs text-muted-foreground">
                      Choose sops-v{tool.approvedVersion}.linux.{tool.architecture}. Core verifies the file before
                      installation.
                    </span>
                  </label>
                  {wrongSize && (
                    <p role="alert" className="text-destructive">
                      Choose the approved Linux {tool.architecture} binary.
                    </p>
                  )}
                </CollapsibleContent>
              </Collapsible>
            </>
          )}
          {error && (
            <p role="alert" className="text-destructive">
              {error}
            </p>
          )}
          {busy && (
            <p role="status" className="flex items-center gap-2">
              <LoaderCircle aria-hidden className="size-4 animate-spin" />
              {canChange ? (remove ? 'Removing SOPS…' : 'Verifying and installing SOPS…') : 'Checking SOPS…'}
            </p>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" disabled={busy} onClick={() => setOpen(false)}>
              {children ? 'Cancel' : 'Done'}
            </Button>
            {children && (
              <Button
                type="button"
                variant={remove && canChange ? 'destructive' : 'default'}
                disabled={disabled || busy || (canChange && !!offline && (!file || wrongSize))}
                onClick={() => void run(!!canChange)}>
                {error
                  ? 'Retry'
                  : readyToContinue && onReady
                    ? 'Continue'
                    : !canChange
                      ? 'Check again'
                      : remove
                        ? 'Remove SOPS'
                        : onReady
                          ? `${action} and continue`
                          : action}
              </Button>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}

const toolDetails: Record<string, [ComponentType<{ className?: string }>, string]> = {
  'Docker CLI': [CitadelIcons.Container, 'Run Docker commands'],
  Compose: [CitadelIcons.Stack, 'Manage Compose projects'],
  Buildx: [CitadelIcons.Build, 'Build container images'],
  Git: [CitadelIcons.GitRepository, 'Fetch repositories and revisions'],
  OpenSSH: [Terminal, 'Connect to Git repositories over SSH'],
  Restic: [CitadelIcons.BackupPolicy, 'Back up and restore data'],
  Deno: [CitadelIcons.Script, 'Run automation scripts'],
  Cosign: [ShieldCheck, 'Verify signed releases'],
  Shoutrrr: [CitadelIcons.AlertChannel, 'Send alert notifications'],
  'PostgreSQL clients': [Database, 'Back up and restore the Core database'],
  pg_dump: [Database, 'Export database backups'],
  pg_restore: [Database, 'Restore database backups'],
  psql: [Database, 'Run database operations'],
  createdb: [Database, 'Create recovery databases'],
  SOPS: [CitadelIcons.Secret, 'Decrypt environment files for Stacks, Deployments and Swarm Services'],
};

type ToolRowProps = {
  name: string;
  type: 'Bundled' | 'Externally managed' | 'Optional';
  version?: string | null;
  message?: string | null;
  status?: string | null;
  children?: ReactNode;
};

function ToolRow({ name, type, version, message, status, children }: ToolRowProps) {
  const [Icon, purpose] = toolDetails[name] ?? [Wrench, ''];
  return (
    <TableRow className="@max-3xl:grid @max-3xl:grid-cols-[1fr_auto] @max-3xl:items-center @max-3xl:gap-1.5 @max-3xl:p-3 @max-3xl:[&>td]:h-auto @max-3xl:[&>td]:p-0">
      <TableCell className="font-medium whitespace-normal">
        <span className="flex items-center gap-2">
          <Icon className="size-4 shrink-0 text-muted-foreground" />
          {name}
        </span>
      </TableCell>
      <TableCell className="whitespace-normal text-muted-foreground @max-3xl:col-span-2">
        {purpose}
        {message && <p className="mt-1 text-xs text-foreground">{message}</p>}
      </TableCell>
      <TableCell>
        {type === 'Optional' ? (
          <Badge variant="outline" className="text-primary">
            {type}
          </Badge>
        ) : (
          <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
            {type === 'Bundled' && (
              <span title="Managed by the Citadel image">
                <LockKeyhole className="size-3.5" aria-label="Managed by the Citadel image" />
              </span>
            )}
            {type}
          </span>
        )}
      </TableCell>
      <TableCell className="font-mono text-xs whitespace-normal break-all @max-3xl:text-right">
        {version ?? '—'}
      </TableCell>
      <TableCell className="@max-3xl:col-start-2 @max-3xl:row-start-1 @max-3xl:text-right">
        <StateBadge kind="tool" value={status} tone={type !== 'Optional' && !version ? 'unknown' : undefined} />
      </TableCell>
      <TableCell className="@max-3xl:col-span-2 @max-3xl:empty:hidden">
        {children && (
          <div className="flex flex-wrap items-center justify-end gap-2 empty:hidden @5xl:flex-nowrap">{children}</div>
        )}
      </TableCell>
    </TableRow>
  );
}

export function InstanceTools() {
  const tools = useRead('getInstanceTools');
  const availability = useSopsAvailability(true);
  const tool = availability.data?.data;
  const rows = tools.data?.data;
  const action = installAction(tool);
  if (tools.isError || availability.isError)
    return (
      <div role="alert" className="flex items-center gap-3 text-sm">
        Could not load Core tools.
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={() => {
            void tools.refetch();
            void availability.refetch();
          }}>
          Retry
        </Button>
      </div>
    );
  if (!tool || !rows)
    return (
      <p role="status" className="py-8 text-center text-muted-foreground">
        Checking Core tools…
      </p>
    );
  return (
    <div className="@container">
      <Table aria-label="Core tools" className="@3xl:@max-5xl:[&_:is(td,th)]:px-2">
        <TableHeader className="@max-3xl:sr-only">
          <TableRow>
            <TableHead>Tool</TableHead>
            <TableHead>Purpose</TableHead>
            <TableHead>Type</TableHead>
            <TableHead aria-label="Installed version">Version</TableHead>
            <TableHead>Status</TableHead>
            <TableHead className="w-px">
              <span className="sr-only">Actions</span>
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((row) => (
            <ToolRow
              key={row.name}
              name={row.name}
              version={row.version}
              type={row.bundled ? 'Bundled' : 'Externally managed'}
              status={row.version ? 'Installed' : 'Unavailable'}
            />
          ))}
          <ToolRow name="SOPS" type="Optional" version={tool.version} message={tool.message} status={tool.state}>
            {/* A change can be visible even when the final audit or directory sync failed.
                Keep the dialog mounted so the response can still explain the outcome. */}
            <SopsInstallControl>
              {action && (
                <>
                  <Download aria-hidden />
                  {action} v{tool.approvedVersion}
                </>
              )}
            </SopsInstallControl>
            <SopsInstallControl remove>{tool.canManage && tool.ready && 'Remove'}</SopsInstallControl>
          </ToolRow>
        </TableBody>
      </Table>
    </div>
  );
}
