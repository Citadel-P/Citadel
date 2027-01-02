import { CitadelIcons } from '@/lib/icons';
import { Check, Clipboard, Eye, KeyRound, LoaderCircle, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { toast } from 'sonner';
import { LicenseStatus, type LicenseView } from '@/api/generated/api.types';
import { ConfirmDeleteDialog } from '@/components/custom/confirm-delete-dialog';
import { OverviewCard, OverviewRow } from '@/components/custom/overview-card';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog';
import { Skeleton } from '@/components/ui/skeleton';
import { Textarea } from '@/components/ui/textarea';
import { useCopyToClipboard } from '@/hooks/useCopyToClipboard';
import { ownsErrorFeedback } from '@/lib/action-feedback';
import { useMutate, type useRead } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';

type RequestQuery = ReturnType<typeof useRead<'getLicenseRequest'>>;

export function LicenseManagement({
  license,
  requestQuery,
  refresh,
}: {
  license: LicenseView;
  requestQuery: RequestQuery;
  refresh: () => Promise<void>;
}) {
  const [confirmRemoveOpen, setConfirmRemoveOpen] = useState(false);
  const remove = useMutate('removeLicense', {
    onSuccess: async () => {
      setConfirmRemoveOpen(false);
      await refresh();
      toast.success('License removed.');
    },
  });
  const installed = license.status !== LicenseStatus.Community;
  return (
    <OverviewCard title="License management">
      <LicenseRequest query={requestQuery} />
      <OverviewRow
        label="Signed license"
        description={
          installed ? 'Replace the installed license with a new one.' : 'Install a license issued for this instance.'
        }>
        <div>
          <InstallLicense installed={installed} refresh={refresh} disabled={remove.isPending} />
        </div>
      </OverviewRow>
      {license.licenseId && (
        <OverviewRow
          label="Remove license"
          description="Return to Community and keep existing configuration and history.">
          <div>
            <Button
              type="button"
              size="sm"
              variant="destructive-outline"
              className="font-normal"
              disabled={remove.isPending}
              onClick={() => setConfirmRemoveOpen(true)}>
              <Trash2 /> Remove
            </Button>
            <ConfirmDeleteDialog
              type="License"
              open={confirmRemoveOpen}
              title="Remove license"
              confirmLabel="Remove"
              count={1}
              isPending={remove.isPending}
              onOpenChange={setConfirmRemoveOpen}
              onConfirm={() => remove.mutate({})}
              description="Removing this license returns Citadel to Community. Eligible Workflow, Script and backup schedules continue. Script events, webhooks that run actions, automatic Agent selection and Service Account execution pause. Saved settings and history are kept."
            />
          </div>
        </OverviewRow>
      )}
    </OverviewCard>
  );
}

function LicenseRequest({ query }: { query: RequestQuery }) {
  const [copied, copy] = useCopyToClipboard(3000);
  const request = query.data?.data;
  if (query.isLoading)
    return (
      <div className="py-3">
        <Skeleton className="h-10 w-full" />
      </div>
    );
  if (query.isError || !request)
    return (
      <div className="space-y-2 py-3">
        <p className="text-sm">License request</p>
        <ResourceReadError error={query.error} refetch={query.refetch} isFetching={query.isFetching} />
      </div>
    );
  const json = JSON.stringify(request, null, 2);
  const copyButton = (
    <Button type="button" variant="outline" size="sm" className="font-normal" onClick={() => copy(json)}>
      {copied === json ? <Check className="text-status-success" /> : <Clipboard />}
      {copied === json ? 'Copied' : 'Copy request'}
    </Button>
  );
  return (
    <OverviewRow label="License request" description="Send this request to your license issuer.">
      <div className="flex flex-wrap items-center gap-2">
        <Dialog>
          <DialogTrigger asChild>
            <Button type="button" size="icon-sm" variant="outline" title="View request" aria-label="View request">
              <Eye />
            </Button>
          </DialogTrigger>
          <DialogContent>
            <DialogHeader>
              <DialogTitle icon={CitadelIcons.License}>License request</DialogTitle>
              <DialogDescription>
                These details identify this Citadel installation to your license issuer.
              </DialogDescription>
            </DialogHeader>
            <pre className="min-w-0 overflow-auto rounded-md border bg-muted/30 p-3 text-xs leading-relaxed whitespace-pre-wrap wrap-anywhere">
              {json}
            </pre>
            <DialogFooter>{copyButton}</DialogFooter>
          </DialogContent>
        </Dialog>
        {copyButton}
      </div>
    </OverviewRow>
  );
}

function InstallLicense({
  installed,
  disabled,
  refresh,
}: {
  installed: boolean;
  disabled: boolean;
  refresh: () => Promise<void>;
}) {
  const [open, setOpen] = useState(false);
  const [input, setInput] = useState('');
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const install = useMutate('installLicense', ownsErrorFeedback);
  const title = installed ? 'Replace license' : 'Install license';

  function changeOpen(next: boolean) {
    if (pending) return;
    setOpen(next);
    setInput('');
    setError('');
  }

  async function submit() {
    const license = input.trim();
    if (!license || pending) return;
    setPending(true);
    setError('');
    try {
      await install.savePrivate({ data: { license } });
      setInput('');
      await refresh();
      setOpen(false);
      toast.success('License installed.');
    } catch (error) {
      setError(requestErrorMessage(error));
    } finally {
      setPending(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={changeOpen}>
      <DialogTrigger asChild>
        <Button type="button" variant="outline" size="sm" disabled={disabled}>
          <KeyRound /> {title}
        </Button>
      </DialogTrigger>
      <DialogContent showCloseButton={!pending}>
        <DialogHeader>
          <DialogTitle icon={CitadelIcons.License}>{title}</DialogTitle>
          <DialogDescription>
            Paste the complete contents of your .citadel-license file. Citadel verifies it locally.
            {installed && ' A successful installation replaces the current license.'}
          </DialogDescription>
        </DialogHeader>
        <form
          className="grid min-w-0 gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}>
          <div className="grid grid-cols-1 gap-2">
            <label htmlFor="signed-license" className="text-sm">
              Signed license
            </label>
            <Textarea
              id="signed-license"
              value={input}
              onChange={(event) => {
                setInput(event.target.value);
                setError('');
              }}
              disabled={pending}
              autoComplete="off"
              spellCheck={false}
              aria-invalid={Boolean(error)}
              aria-describedby={error ? 'license-error' : undefined}
              className="max-h-56 min-h-32 resize-y font-mono text-xs wrap-anywhere md:text-xs"
            />
            {error && (
              <p id="license-error" role="alert" className="text-sm text-destructive">
                {error}
              </p>
            )}
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              className="font-normal"
              disabled={pending}
              onClick={() => changeOpen(false)}>
              Cancel
            </Button>
            <Button type="submit" disabled={pending || !input.trim()}>
              {pending && <LoaderCircle className="animate-spin" />} {installed ? 'Replace' : 'Install'}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
