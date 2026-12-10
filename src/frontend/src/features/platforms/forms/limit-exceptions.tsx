import { useExpiryClock } from './use-expiry-clock';
import { useState } from 'react';
import { Link } from 'react-router';
import { Gauge, Pencil, Plus } from 'lucide-react';
import { DetailSection } from '@/components/custom/resource-detail';
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogFooter,
} from '@/components/ui/dialog';
import { ResourceLimitInput, SecurityRuleRow } from './security-fields';
import { useQueryClient } from '@tanstack/react-query';
import {
  LookupResourceType,
  ExceptionMetric,
  ExceptionScope,
  type WorkloadLimitExceptionView,
} from '@/api/generated/api.types';
import { ResourceSelectorField } from '@/components/custom/common';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Timestamp } from '@/components/custom/timestamp';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useRead, useMutate } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';
import { CitadelIcons } from '@/lib/icons';

const workloads = [LookupResourceType.Deployment, LookupResourceType.Stack, LookupResourceType.SwarmService] as const;
type Workload = (typeof workloads)[number];

export function exceptionLimit(entry: WorkloadLimitExceptionView) {
  if (entry.access) return entry.access;
  if (entry.maximum == null) return 'Unavailable';
  return entry.metric === ExceptionMetric.Cpu ? `${entry.maximum / 1e9} cores` : `${entry.maximum / 1048576} MiB`;
}

export function LimitExceptions({ platformId, swarm }: { platformId: string; swarm: boolean }) {
  const list = useRead('listPlatformExceptionWorkloads', { id: platformId });
  const [dialog, setDialog] = useState<{ kind: Workload; id?: string; name?: string }>();
  const entries = list.data?.data.items ?? [];
  const now = useExpiryClock(entries.map((row) => Date.parse(row.expiresAt ?? '')));
  const active = entries.filter((row) => !row.expiresAt || Date.parse(row.expiresAt) > now);
  return (
    <DetailSection
      title="Workload resource exceptions"
      icon={Gauge}
      actions={
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={() => setDialog({ kind: LookupResourceType.Deployment })}>
          <Plus /> Add exception
        </Button>
      }>
      {list.isLoading ? (
        <p>Loading exceptions…</p>
      ) : list.isError ? (
        <p role="alert">{requestErrorMessage(list.error)}</p>
      ) : active.length === 0 ? (
        <p className="text-sm text-muted-foreground">No workloads have active exceptions.</p>
      ) : (
        <ul className="divide-y">
          {active.map((row) => {
            const kind = workloads.find((type) => type === row.kind);
            if (!kind) return null;
            const Icon = CitadelIcons[kind];
            return (
              <li key={kind + row.id} className="flex items-center gap-3 py-2">
                <Icon aria-hidden="true" className="size-4 text-muted-foreground" />
                <span className="min-w-0 flex-1 truncate text-sm">
                  {row.name}{' '}
                  <span className="text-xs text-muted-foreground">
                    · {kind === 'SwarmService' ? 'Swarm Service' : kind}
                  </span>
                </span>
                <Button
                  size="sm"
                  variant="ghost"
                  aria-label={'Edit exceptions for ' + row.name}
                  onClick={() => setDialog({ kind, id: row.id, name: row.name })}>
                  <Pencil /> Edit
                </Button>
              </li>
            );
          })}
        </ul>
      )}
      <Dialog
        open={!!dialog}
        onOpenChange={(open) => {
          if (!open) setDialog(undefined);
        }}>
        {dialog && (
          <DialogContent>
            <DialogHeader>
              <DialogTitle>{dialog.name ? 'Manage exceptions · ' + dialog.name : 'Add workload exception'}</DialogTitle>
              <DialogDescription>
                Approve specific access or a higher resource limit for this workload.
              </DialogDescription>
            </DialogHeader>
            {!dialog.name && (
              <div className="grid gap-3">
                <Select value={dialog.kind} onValueChange={(v) => setDialog({ kind: v as Workload })}>
                  <SelectTrigger aria-label="Workload type">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {workloads.map((v) => {
                      const Icon = CitadelIcons[v];
                      return (
                        <SelectItem key={v} value={v}>
                          <Icon />
                          {v === 'SwarmService' ? 'Swarm Service' : v}
                        </SelectItem>
                      );
                    })}
                  </SelectContent>
                </Select>
                <ResourceSelectorField
                  key={dialog.kind}
                  targetType={dialog.kind}
                  platformId={platformId}
                  placeholder="Choose workload"
                  selected={dialog.id}
                  onSelect={(v) => setDialog({ ...dialog, id: v?.id })}
                />
              </div>
            )}
            {dialog.id && (
              <WorkloadExceptions
                key={dialog.kind + dialog.id}
                id={platformId}
                resourceId={dialog.id}
                kind={dialog.kind}
                compose={dialog.kind === LookupResourceType.Stack && !swarm}
              />
            )}
            <DialogFooter>
              <DialogClose asChild>
                <Button type="button" variant="outline">
                  Done
                </Button>
              </DialogClose>
            </DialogFooter>
          </DialogContent>
        )}
      </Dialog>
    </DetailSection>
  );
}

function WorkloadExceptions({
  id,
  kind,
  resourceId,
  compose,
}: {
  id: string;
  kind: Workload;
  resourceId: string;
  compose: boolean;
}) {
  const params = { id, kind, resourceId };
  const query = useRead('listWorkloadLimitExceptions', params);
  const client = useQueryClient();
  const fmt = useProfileDateTimeFormatter();
  const current = query.data?.data;
  const now = useExpiryClock((current?.items ?? []).map((item) => Date.parse(item.expiresAt ?? '')));
  const [metric, setMetric] = useState(ExceptionMetric.Memory);
  const [maximum, setMaximum] = useState<number | null>(null);
  const [fingerprint, setFingerprint] = useState<string>();
  const [service, setService] = useState('');
  const [reason, setReason] = useState('');
  const [expiry, setExpiry] = useState('');
  const [subject, setSubject] = useState('All');
  const [subjectId, setSubjectId] = useState<string>();
  const team = useRead('getTeam', { id: subjectId ?? '' }, { enabled: subject === 'Team' && !!subjectId });
  const principal = subject === 'Team' ? team.data?.data?.actorId : subjectId;
  async function reconcile() {
    await Promise.all([
      client.invalidateQueries({ queryKey: ['listWorkloadLimitExceptions', params] }),
      client.invalidateQueries({ queryKey: ['getWorkloadProtections', params] }),
      client.invalidateQueries({ queryKey: ['getPlatformSecurity', { id }] }),
      client.invalidateQueries({ queryKey: ['listPlatformExceptionWorkloads', { id }] }),
    ]);
  }
  const grant = useMutate('grantWorkloadLimitException', {
    onSuccess: async () => {
      setReason('');
      setMaximum(null);
      setFingerprint(undefined);
      await reconcile();
    },
  });
  const revoke = useMutate('revokeWorkloadLimitException', { onSuccess: reconcile });
  if (query.isLoading) return <p>Loading exceptions…</p>;
  if (query.error) return <p role="alert">{requestErrorMessage(query.error)}</p>;
  if (!current) return <p role="alert">Exceptions unavailable.</p>;
  const request = current.requests?.find((r) => r.fingerprint === fingerprint && r.metric === metric);
  const host =
    metric === ExceptionMetric.HostNetwork ||
    metric === ExceptionMetric.HostDevice ||
    metric === ExceptionMetric.HostPath;
  const pending = grant.isPending || revoke.isPending;
  const error = grant.error || revoke.error || team.error;
  return (
    <div className="space-y-4 text-sm">
      {current.items.length === 0 ? (
        <p>No exceptions for this workload.</p>
      ) : (
        <ul className="divide-y">
          {current.items.map((item) => (
            <li key={item.id} className="flex flex-wrap items-start justify-between gap-2 py-2">
              <div>
                <span className="font-medium">
                  {item.service && item.service + ' · '}
                  {exceptionLimit(item)}
                </span>{' '}
                · {item.reason}
                <p className="text-muted-foreground">
                  {item.principal ? 'Selected principal ' + item.principal : 'All authorized executions'} · Created{' '}
                  <Timestamp value={item.createdAt} formatDateTime={fmt} /> by {item.creator}
                  {item.expiresAt && (
                    <>
                      {' '}
                      · {Date.parse(item.expiresAt) <= now ? 'Expired' : 'Expires'}{' '}
                      <Timestamp value={item.expiresAt} formatDateTime={fmt} />
                    </>
                  )}
                  {item.revokedAt && ' · Revoked'}
                </p>
              </div>
              {!item.revokedAt && (
                <Button
                  variant="outline"
                  size="sm"
                  className="font-normal"
                  disabled={pending}
                  onClick={() =>
                    revoke.mutate({ ...params, exceptionId: item.id, query: { revision: current.revision } })
                  }>
                  Revoke
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
      <form
        className="grid gap-3 md:max-w-xl"
        onSubmit={(e) => {
          e.preventDefault();
          if (host && !request) return;
          grant.mutate({
            ...params,
            data: {
              revision: current.revision,
              metric,
              maximum: host ? null : maximum,
              fingerprint: host ? request?.fingerprint : null,
              reason,
              service: host ? request?.service : kind === LookupResourceType.Stack ? service : null,
              expiresAt: expiry ? new Date(expiry).toISOString() : null,
              scope: subject === 'All' ? ExceptionScope.AuthorizedWorkloadExecutions : ExceptionScope.SelectedPrincipal,
              principal: subject === 'All' ? null : principal,
            },
          });
        }}>
        {!host && kind === LookupResourceType.Stack && (
          <label htmlFor="platform-security-service">
            Compose service
            <Input
              id="platform-security-service"
              required
              value={service}
              onChange={(e) => setService(e.target.value)}
            />
          </label>
        )}
        <label htmlFor="platform-security-metric">
          Exception type
          <Select
            value={metric}
            onValueChange={(v) => {
              setMetric(v as ExceptionMetric);
              setMaximum(null);
              setFingerprint(undefined);
            }}>
            <SelectTrigger id="platform-security-metric">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={ExceptionMetric.Memory}>Memory (MiB)</SelectItem>
              <SelectItem value={ExceptionMetric.Cpu}>CPU (cores)</SelectItem>
              {(kind === LookupResourceType.Deployment || compose) && (
                <SelectItem value={ExceptionMetric.HostNetwork}>Host networking</SelectItem>
              )}
              {(kind === LookupResourceType.Deployment || compose) && (
                <SelectItem value={ExceptionMetric.HostPath}>Host bind mount</SelectItem>
              )}
              {compose && <SelectItem value={ExceptionMetric.HostDevice}>Host device</SelectItem>}
            </SelectContent>
          </Select>
        </label>
        {host ? (
          <fieldset>
            <legend className="text-sm">Requests from the latest workload check</legend>
            {current.requests?.some((r) => r.metric === metric && !r.checkedCommit) && (
              <p className="mt-1 text-xs text-muted-foreground">
                <Link
                  className="table-link font-medium text-foreground"
                  to={`/${kind === LookupResourceType.Stack ? 'stacks' : 'deployments'}/edit/${resourceId}#config`}
                  target="_blank"
                  rel="noopener noreferrer">
                  Review workload configuration
                </Link>
                {' · '}Changes to the checked configuration require a new approval.
              </p>
            )}
            {current.requests
              ?.filter((r) => r.metric === metric)
              .map((r) => (
                <SecurityRuleRow
                  key={r.fingerprint}
                  label={[r.service, r.access].filter(Boolean).join(' · ')}
                  description={[r.image, r.checkedCommit && `Checked Git commit ${r.checkedCommit}`]
                    .filter(Boolean)
                    .join(' · ')}>
                  {(id, descriptionId) => (
                    <input
                      id={id}
                      aria-describedby={descriptionId}
                      type="radio"
                      name="host-request"
                      checked={fingerprint === r.fingerprint}
                      onChange={() => setFingerprint(r.fingerprint)}
                    />
                  )}
                </SecurityRuleRow>
              ))}
            {!current.requests?.some((r) => r.metric === metric) && (
              <p className="text-xs text-muted-foreground">
                No eligible request. Use a digest-pinned image and explicit host access settings. For Compose approvals,
                enter those values directly in the definition.
              </p>
            )}
          </fieldset>
        ) : (
          <ResourceLimitInput
            required
            metric={metric === ExceptionMetric.Cpu ? 'Cpu' : 'Memory'}
            value={maximum}
            onChange={setMaximum}
          />
        )}
        <label htmlFor="platform-security-reason">
          Reason
          <Input
            id="platform-security-reason"
            required
            maxLength={500}
            value={reason}
            onChange={(e) => setReason(e.target.value)}
          />
        </label>
        <label htmlFor="platform-security-expiry">
          Expires (optional)
          <Input
            id="platform-security-expiry"
            type="datetime-local"
            value={expiry}
            onChange={(e) => setExpiry(e.target.value)}
          />
        </label>
        <label htmlFor="platform-security-scope">
          Execution scope
          <Select
            value={subject}
            onValueChange={(v) => {
              setSubject(v);
              setSubjectId(undefined);
            }}>
            <SelectTrigger id="platform-security-scope">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="All">All authorized executions, including automation</SelectItem>
              {current.canDelegate && (
                <>
                  <SelectItem value="User">Selected user</SelectItem>
                  <SelectItem value="Team">Selected team</SelectItem>
                </>
              )}
            </SelectContent>
          </Select>
        </label>
        {subject !== 'All' && (
          <ResourceSelectorField
            key={subject}
            targetType={subject === 'Team' ? LookupResourceType.Team : LookupResourceType.UserActor}
            selected={subjectId}
            onSelect={(v) => setSubjectId(v?.id)}
            placeholder={'Choose ' + subject.toLowerCase()}
          />
        )}
        {error && (
          <p role="alert" className="text-destructive">
            {requestErrorMessage(error)}
          </p>
        )}
        <Button
          type="submit"
          className="justify-self-start"
          variant="outline"
          disabled={
            pending ||
            (host ? !request : maximum == null || !Number.isSafeInteger(maximum) || maximum <= 0) ||
            !reason.trim() ||
            (subject !== 'All' && !principal)
          }>
          Grant exception
        </Button>
      </form>
    </div>
  );
}
