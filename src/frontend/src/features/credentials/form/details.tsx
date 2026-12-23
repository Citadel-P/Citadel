import { useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { toast } from 'sonner';
import { CalendarDays, Clock3, Folder, Globe, History, Layers, LoaderCircle, Settings2 } from 'lucide-react';
import { CopyToClipboard } from '@/components/custom/copy-to-clipboard';
import { cn } from '@/lib/utils';
import { AlertMessage } from '@/components/custom/alert-message';
import { Timestamp } from '@/components/custom/timestamp';
import { Button } from '@/components/ui/button';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { globalSearchResourceMetadata } from '@/features/search/global-search-metadata';
import { CitadelIcons } from '@/lib/icons';
import { methodIcons, methodLabels, usageOptions } from '../methods';
import { AuthorizedCredentialView } from '@/api/generated/api.types';
import { useMutate, useRead } from '@/lib/hooks';

type Props = { resource: AuthorizedCredentialView };

export function CredentialSummary({ resource }: Props) {
  const usage = usageOptions.find(({ value }) => value === resource.usage);
  const infisical = resource.method === 'Infisical';
  const details = [
    { icon: usage?.icon ?? CitadelIcons.Credential, label: 'Resource type', value: usage?.label ?? resource.usage },
    { icon: methodIcons[resource.method], label: 'Method', value: methodLabels[resource.method] },
    { icon: Globe, label: 'Destination', value: resource.destination, className: 'col-span-2 flex-[1.7]' },
    {
      icon: Folder,
      label: infisical ? 'Project ID' : 'Project',
      value:
        infisical && resource.project ? (
          <CopyToClipboard textToCopy={resource.project} groupClassName="md:h-5" textClassName="font-mono text-xs" />
        ) : (
          resource.project
        ),
      className: infisical ? 'col-span-2 flex-[1.7] @min-[55rem]:min-w-80' : undefined,
    },
    { icon: Layers, label: 'Environment', value: resource.environment },
    { icon: Settings2, label: 'Config', value: resource.config },
    { icon: Folder, label: 'Mount path', value: resource.mountPath },
  ];
  return (
    <div className="@container">
      <dl
        aria-label="Credential details"
        className="grid grid-cols-2 gap-3 @min-[48rem]:-mx-3 @min-[48rem]:flex @min-[48rem]:gap-0 @min-[48rem]:divide-x">
        {details.map(
          ({ icon: Icon, label, value, className }) =>
            value && (
              <div key={label} className={cn('min-w-0 flex-1 space-y-1 @min-[48rem]:px-3', className)}>
                <dt className="flex items-center gap-1.5 text-xs text-muted-foreground">
                  <Icon className="size-3.5 shrink-0" aria-hidden="true" />
                  {label}
                </dt>
                <dd className="text-sm font-medium [overflow-wrap:anywhere]">{value}</dd>
              </div>
            ),
        )}
      </dl>
    </div>
  );
}

export function Authentication({ resource, actions }: Props & { actions: ReactNode }) {
  const formatDateTime = useProfileDateTimeFormatter();
  return (
    <div className="flex flex-wrap items-center justify-between gap-3">
      <dl className="flex flex-wrap items-center gap-x-6 gap-y-2 text-xs text-muted-foreground">
        <div className="flex items-center gap-1.5">
          <dt>
            <History aria-hidden className="size-3.5" />
            <span className="sr-only">Login material</span>
          </dt>
          <dd className="font-medium text-foreground">Revision {resource.materialRevision}</dd>
        </div>
        {[
          { label: 'Created', Icon: CalendarDays, value: resource.createdAt },
          { label: 'Updated', Icon: Clock3, value: resource.updatedAt },
        ].map(({ label, Icon, value }) => (
          <div key={label} className="flex items-center gap-1.5">
            <dt className="flex items-center gap-1.5">
              <Icon aria-hidden className="size-3.5" />
              {label}
            </dt>
            <dd>
              <Timestamp value={value} formatDateTime={formatDateTime} className="text-xs font-medium" />
            </dd>
          </div>
        ))}
      </dl>
      {actions}
    </div>
  );
}

export function LinkedResources({ resource }: Props) {
  const { data, isLoading, error, refetch } = useRead('getCredentialUsage', { id: resource.id });
  const { mutateAsync: testLogin } = useMutate('testCredential');
  const [pendingId, setPendingId] = useState<string>();
  async function check(targetId: string) {
    setPendingId(targetId);
    try {
      await testLogin({ id: resource.id, data: { targetId } });
      toast.success(
        resource.usage === 'Git'
          ? 'Remote references are readable.'
          : 'Provider login succeeded. Push access was not tested.',
      );
    } catch {
      toast.error('Read check failed. Verify target access and authentication.');
    } finally {
      setPendingId(undefined);
    }
  }

  if (isLoading)
    return (
      <p role="status" className="text-sm text-muted-foreground">
        Loading linked resources…
      </p>
    );
  if (error)
    return (
      <AlertMessage
        type="error"
        title="Could not load linked resources."
        action={
          <Button type="button" size="sm" variant="outline" onClick={() => void refetch()}>
            Retry
          </Button>
        }
      />
    );
  if (!data?.data.length)
    return <p className="text-sm text-muted-foreground">No linked resources are visible to you.</p>;
  return (
    <ul aria-label="Linked resources" className="@container max-w-2xl divide-y rounded-md border bg-background">
      {data.data.map((item) => {
        const type = item.resourceType;
        const login = type === 'GitRepository' || type === 'Registry';
        const workload = type === 'Stack' || type === 'Deployment' || type === 'SwarmService';
        const tab = workload ? '#bindings' : type === 'Build' || type === 'BackupRepository' ? '#config' : '';
        const meta = globalSearchResourceMetadata[type as keyof typeof globalSearchResourceMetadata];
        const Icon = meta?.icon ?? CitadelIcons.Binding;
        const path = type === 'Global' ? '/bindings' : meta?.getDetailsPath?.(item.id);
        const label = type === 'Global' ? 'Configuration' : (meta?.singularLabel ?? type);
        return (
          <li
            key={type + item.id}
            className={cn(
              'grid items-center gap-x-4 gap-y-2 px-4 py-2.5 transition-colors hover:bg-muted/40',
              login ? '@sm:grid-cols-[minmax(0,1fr)_auto]' : '@sm:grid-cols-[40%_minmax(0,1fr)]',
            )}>
            <div className="flex min-w-0 items-center gap-2.5">
              <Icon aria-hidden className="size-4 shrink-0 text-muted-foreground" />
              <div className="min-w-0 text-sm">
                {path ? (
                  <Link
                    id={`credential-target-${item.id}`}
                    className="wrap-anywhere rounded-sm font-medium text-foreground underline-offset-4 hover:underline focus-visible:underline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
                    to={path + tab}>
                    {item.name}
                  </Link>
                ) : (
                  <span className="wrap-anywhere">{item.name}</span>
                )}
                <p className="text-xs text-muted-foreground">{label}</p>
              </div>
            </div>
            {item.secretNames?.length > 0 && (
              <ul
                aria-label={`Secrets used by ${item.name}`}
                className="flex min-w-0 flex-wrap gap-1.5 @max-sm:pl-6.5">
                {item.secretNames.map((name) => (
                  <li key={name} className="min-w-0 rounded-sm bg-muted pl-2">
                    <CopyToClipboard
                      textToCopy={name}
                      copyLabel={`Copy secret name ${name}`}
                      textClassName="font-mono text-xs whitespace-normal [overflow-wrap:anywhere]"
                    />
                  </li>
                ))}
              </ul>
            )}
            {login && item.supportsReadCheck && item.canWrite && resource.canUse && (
              <Button
                type="button"
                size="sm"
                className="justify-self-start @max-sm:ml-6.5"
                aria-describedby={`credential-target-${item.id}`}
                aria-busy={pendingId === item.id}
                disabled={!!pendingId}
                variant="outline"
                onClick={() => check(item.id)}>
                {pendingId === item.id && <LoaderCircle aria-hidden className="animate-spin" />}
                Test read access
              </Button>
            )}
          </li>
        );
      })}
    </ul>
  );
}
