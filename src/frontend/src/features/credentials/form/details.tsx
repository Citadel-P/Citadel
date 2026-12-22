import { useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { toast } from 'sonner';
import { CalendarDays, Clock3, History, LoaderCircle } from 'lucide-react';
import { SectionHeader } from '@/components/custom/page-header';
import { AlertMessage } from '@/components/custom/alert-message';
import { Timestamp } from '@/components/custom/timestamp';
import { Button } from '@/components/ui/button';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { CitadelIcons } from '@/lib/icons';
import { methodIcons, methodLabels } from '../methods';
import { AuthorizedCredentialView } from '@/api/generated/api.types';
import { useMutate, useRead } from '@/lib/hooks';

type Props = { resource: AuthorizedCredentialView };

export function Authentication({ resource, actions }: Props & { actions?: ReactNode }) {
  const formatDateTime = useProfileDateTimeFormatter();
  const MethodIcon = methodIcons[resource.method];
  return (
    <div className="grid min-w-0 gap-4">
      <SectionHeader
        icon={<MethodIcon className="size-4 text-foreground" />}
        title={methodLabels[resource.method]}
        description={
          <span className="font-mono text-xs [overflow-wrap:anywhere]">
            <span className="sr-only">Destination </span>
            {[resource.destination, resource.project, resource.environment, resource.config]
              .filter(Boolean)
              .join(' · ')}
            {resource.mountPath && ' · ' + resource.mountPath}
          </span>
        }
        actions={actions}
      />
      <dl className="flex flex-col gap-x-6 gap-y-2 border-t pt-3 text-xs text-muted-foreground sm:flex-row sm:flex-wrap sm:items-center">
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
    <ul className="divide-y">
      {data.data.map((item) => {
        if (item.resourceType === 'SecretDefinition')
          return (
            <li key={item.id} className="flex items-center justify-between gap-2 py-3 text-sm">
              <span>{item.name}</span>
              <span className="text-muted-foreground">Secret definition</span>
            </li>
          );
        const registry = item.resourceType === 'Registry';
        const Icon = registry ? CitadelIcons.Registry : CitadelIcons.GitRepository;
        return (
          <li key={item.id} className="flex flex-wrap items-center justify-between gap-3 py-3 first:pt-0 last:pb-0">
            <Link
              className="inline-flex min-w-0 items-center gap-2 text-sm font-medium hover:underline"
              to={'/' + (registry ? 'registries' : 'git-repos') + '/edit/' + item.id}>
              <Icon aria-hidden className="size-4 shrink-0 text-muted-foreground" />
              <span id={`credential-target-${item.id}`} className="[overflow-wrap:anywhere]">
                {item.name}
              </span>
            </Link>
            {item.supportsReadCheck && item.canWrite && resource.canUse && (
              <Button
                type="button"
                size="sm"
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
