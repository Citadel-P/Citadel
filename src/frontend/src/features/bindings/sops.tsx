import { SopsInstallControl } from '@/features/instance/tools';
import type { useSopsTest } from './useSopsTest';
import { useState, type ReactNode } from 'react';
import { FileLock2, LoaderCircle, Pencil, ShieldCheck, Unlink } from 'lucide-react';
import { toast } from 'sonner';
import { Link } from 'react-router';
import { StateBadge } from '@/components/custom/state-badge';
import { AlertMessage } from '@/components/custom/alert-message';
import type { Workload } from '@/components/custom/workload-form-parts';
import { ResourceBindingScope } from '@/api/generated/api.types';
import { DropdownActions } from '@/components/custom/dropdown-with-dialog';
import { ResourceBindingsTab } from '@/components/custom/resource-bindings-tab';
import type { EncryptedFileBinding } from '@/components/custom/resource-bindings-table';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { DropdownMenuItem } from '@/components/ui/dropdown-menu';
import { useQueryClient } from '@tanstack/react-query';
import { CredentialPicker } from '@/features/credentials/picker';
import { invalidateCredentials } from '@/features/credentials/queries';
import { useWorkloadReconciliation } from '@/hooks/useWorkloadReconciliation';
import { hasCapability } from '@/lib/resource-capabilities';

export function SopsCredentialRequired({ allowed }: { allowed: boolean }) {
  return (
    <AlertMessage
      type="warning"
      title="SOPS credential required"
      defaultExpanded
      action={
        allowed && (
          <Link className="table-link" to="#bindings">
            Configure binding
          </Link>
        )
      }>
      {allowed
        ? 'Connect an age credential before deployment using Bindings → Add Binding → Encrypted environment file (SOPS).'
        : 'An authorized user must connect an age credential before deployment.'}
    </AlertMessage>
  );
}

const chooseCredential = 'Choose one age credential for all encrypted files in this workload.';
const dialogs = {
  add: { title: 'Add encrypted environment file', description: chooseCredential },
  edit: { title: 'Edit encrypted file binding', description: chooseCredential },
  test: {
    title: 'Test SOPS access',
    description: 'Verify that the connected credential can decrypt these files without showing their values.',
  },
  remove: {
    title: 'Remove SOPS binding?',
    description:
      'Deployment will be blocked until you reconnect a credential. The encrypted files, saved credential and running containers will stay unchanged.',
  },
};
type Mode = keyof typeof dialogs;

export type SopsDialog = {
  mode: Mode;
  paths: string[];
  onClose: () => void;
  onTestStart?: () => void;
  onSaved: (credential?: string | null) => void;
};

export function SopsBindingsTab({
  resource,
  scope,
  actor,
  paths,
  target,
  children,
}: {
  resource: Workload;
  scope: ResourceBindingScope.Stack | ResourceBindingScope.Deployment | ResourceBindingScope.SwarmService;
  actor?: string;
  paths: string[];
  target?: string | null;
  children: (dialog: SopsDialog) => ReactNode;
}) {
  const [dialog, setDialog] = useState<{ key: string; mode: Mode; testRequested: boolean }>();
  const client = useQueryClient();
  const reconcile = useWorkloadReconciliation(scope, resource.id);
  const { platformId } = resource;
  const credentialId =
    resource.capabilities?.canViewResourceBindings && platformId ? resource.spec?.sops?.credentialId : undefined;
  // Fence the dialog to one actor and revision without resetting ordinary binding drafts.
  const key = [actor, resource.id, resource.rowVersion].join('/');
  if (dialog && dialog.key !== key) setDialog(undefined);
  const mode = dialog?.key === key ? dialog.mode : undefined;
  const open = (mode: Mode) => setDialog({ key, mode, testRequested: mode === 'test' });
  // A refresh of the Host files may remount the editor. Only the original Test action may use the key.
  const onTestStart = dialog?.testRequested ? () => setDialog({ ...dialog, testRequested: false }) : undefined;
  const onSaved = (next?: string | null) => {
    void invalidateCredentials(
      client,
      [credentialId, next].filter((id): id is string => !!id),
    );
    reconcile();
    toast.success(
      mode === 'remove' ? 'SOPS binding removed' : mode === 'add' ? 'SOPS binding added' : 'SOPS binding updated',
    );
  };
  const close = () => setDialog(undefined);
  const encryptedFile: EncryptedFileBinding | undefined = credentialId
    ? {
        id: 'sops/' + resource.id,
        kind: 'Encrypted file',
        name: paths[0] ?? 'Restricted file',
        additionalFiles: paths.slice(1),
        source: (
          <span className="inline-flex max-w-64 items-center gap-1.5 text-xs">
            SOPS
            {actor && target && (
              <>
                <span className="text-muted-foreground">·</span>
                <CredentialPicker
                  summary
                  usage="Sops"
                  target={target}
                  value={{ kind: 'Credential', credentialId }}
                  onChange={() => undefined}
                />
              </>
            )}
          </span>
        ),
        menu: actor && (
          <DropdownActions
            items={[
              { id: 'edit', label: 'Edit', icon: <Pencil />, onClick: () => open('edit') },
              { id: 'test', label: 'Test access', icon: <ShieldCheck />, onClick: () => open('test') },
              {
                id: 'remove',
                label: 'Remove binding',
                icon: <Unlink />,
                danger: true,
                separatorBefore: true,
                onClick: () => open('remove'),
              },
            ]}
          />
        ),
      }
    : undefined;
  return (
    <>
      <ResourceBindingsTab
        scope={scope}
        resourceId={resource.id}
        disabled={!hasCapability(resource, 'canWrite')}
        additionalBindingItem={
          actor && (
            <DropdownMenuItem onSelect={() => open(credentialId ? 'edit' : 'add')}>
              <FileLock2 />
              Encrypted environment file (SOPS)
            </DropdownMenuItem>
          )
        }
        encryptedFile={encryptedFile}
      />
      {actor && platformId && mode && (mode === 'add' ? !credentialId : !!credentialId) && (
        <Dialog key={key} open onOpenChange={close}>
          <DialogContent>
            <DialogHeader>
              <DialogTitle icon={FileLock2}>{dialogs[mode].title}</DialogTitle>
            </DialogHeader>
            {children({ mode, paths, onClose: close, onTestStart, onSaved })}
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}

export function SopsSetupInstructions({ children, onClose }: { children: ReactNode; onClose: () => void }) {
  return (
    <>
      <DialogDescription>{children}</DialogDescription>
      <DialogFooter>
        <Button type="button" size="sm" variant="outline" onClick={onClose}>
          Cancel
        </Button>
        <Button asChild size="sm">
          <Link to="#config" onClick={onClose}>
            Go to Config
          </Link>
        </Button>
      </DialogFooter>
    </>
  );
}

export function SopsBindingEditor({
  dialog: { mode, onClose, paths },
  pending,
  changed,
  save,
  children,
}: {
  dialog: SopsDialog;
  pending: boolean;
  changed: boolean;
  save?: () => void;
  children: ReactNode;
}) {
  const removing = mode === 'remove';
  const testOnly = mode === 'test' && !changed;
  return (
    <>
      <DialogDescription>{dialogs[mode].description}</DialogDescription>
      {removing ? (
        <ul className="grid gap-1 font-mono text-xs break-all">
          {paths.map((path) => (
            <li key={path}>{path}</li>
          ))}
        </ul>
      ) : (
        children
      )}
      <DialogFooter>
        <Button type="button" size="sm" variant="outline" disabled={pending} onClick={onClose}>
          {testOnly ? 'Done' : 'Cancel'}
        </Button>
        {!testOnly && (
          <Button
            type="button"
            size="sm"
            variant={removing ? 'destructive' : 'default'}
            disabled={pending || !save || (!removing && !changed)}
            onClick={save}>
            {removing ? 'Remove binding' : mode === 'add' ? 'Add binding' : 'Save changes'}
          </Button>
        )}
      </DialogFooter>
    </>
  );
}

export function SopsCredentialControl({
  target,
  summary,
  locked,
  verification,
  include,
  allowTest = true,
  status,
}: {
  target: string;
  summary: boolean;
  locked: boolean;
  verification: ReturnType<typeof useSopsTest<{ keys: number; revision?: string | null }>>;
  include: (credential: string) => void;
  allowTest?: boolean;
  status?: ReactNode;
}) {
  const { tool, loading, credential, revisionChanged, testing, pending, verified, canTest, check } = verification;
  const disabled = locked || testing;
  return (
    <>
      {loading || tool?.ready ? (
        <div className={summary ? 'min-w-0 truncate' : 'w-full min-w-0'}>
          <CredentialPicker
            key={credential}
            usage="Sops"
            target={target}
            summary={summary}
            checkingAvailability={loading}
            disabled={disabled || loading}
            value={credential ? { kind: 'Credential', credentialId: credential } : undefined}
            onRevisionChange={revisionChanged}
            onChange={(v) => {
              if (v.kind !== 'Credential' || disabled || !tool?.ready) return;
              if (verification.select(v.credentialId)) include(v.credentialId);
            }}
          />
        </div>
      ) : (
        <SopsInstallControl disabled={disabled}>
          {tool?.canManage ? 'Set up SOPS' : 'Check SOPS availability'}
        </SopsInstallControl>
      )}
      <span role="status" className="text-xs text-muted-foreground empty:hidden">
        {testing || pending ? (
          <span className="inline-flex items-center gap-1.5">
            <LoaderCircle aria-hidden className="size-3.5 motion-safe:animate-spin" />
            Testing…
          </span>
        ) : verified ? (
          <StateBadge
            value="Valid"
            title={verified.revision ?? undefined}
            label={`Verified · ${verified.keys} ${verified.keys === 1 ? 'key' : 'keys'}`}
          />
        ) : (
          status
        )}
      </span>
      {allowTest && credential && tool?.ready && (
        <Button type="button" size="sm" variant="outline" disabled={disabled || !canTest || pending} onClick={check}>
          Test access
        </Button>
      )}
    </>
  );
}
