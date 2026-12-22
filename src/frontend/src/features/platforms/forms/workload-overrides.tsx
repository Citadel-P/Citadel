import { useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { Gauge, Pencil, Plus } from 'lucide-react';
import { LicensedFeatureDescription } from '@/components/custom/license-feature-indicator';
import { DetailSection } from '@/components/custom/resource-detail';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogFooter,
} from '@/components/ui/dialog';
import { type HostCapacity, limitCeilingErrors, ResourceLimitInput, SecurityRuleRow } from './security-fields';
import { lockedProtection, protectionGroups, ruleDescriptions, rules } from './protection-rules';
import {
  LookupResourceType,
  PlatformProtection,
  RuleChoice,
  type WorkloadOverrides,
  type WorkloadOverridesView,
  type PlatformWorkloadPolicy,
} from '@/api/generated/api.types';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { ResourceSelectorField } from '@/components/custom/common';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { useRead, useMutate } from '@/lib/hooks';
import { canShowCachedResource, requestErrorMessage } from '@/lib/request-error';
import { CitadelIcons } from '@/lib/icons';

const workloads = [LookupResourceType.Deployment, LookupResourceType.Stack, LookupResourceType.SwarmService] as const;
type Workload = (typeof workloads)[number];

export function WorkloadOverridesSection({
  platformId,
  swarm,
  capacity,
}: {
  platformId: string;
  swarm: boolean;
  capacity?: HostCapacity;
}) {
  const list = useRead('listPlatformWorkloadOverrides', { id: platformId });
  const [dialog, setDialog] = useState<{ kind: Workload; id?: string; name?: string }>();
  const entries = list.data?.data.items ?? [];
  return (
    <DetailSection
      title="Workload overrides"
      icon={Gauge}
      actions={
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={!list.data?.data.canEdit}
          onClick={() => setDialog({ kind: LookupResourceType.Deployment })}>
          <Plus /> Add override
        </Button>
      }>
      {list.data?.data.canEdit === false && (
        <LicensedFeatureDescription requiredLicense="Team">
          Customize protections for individual workloads. Administrators can still reset existing overrides.
        </LicensedFeatureDescription>
      )}
      {list.isLoading ? (
        <p>Loading overrides…</p>
      ) : list.isError ? (
        <p role="alert">{requestErrorMessage(list.error)}</p>
      ) : entries.length === 0 ? (
        <p className="text-sm text-muted-foreground">All workloads inherit the Platform defaults.</p>
      ) : (
        <ul className="divide-y">
          {entries.map((row) => {
            const kind = workloads.find((type) => type === row.kind);
            if (!kind) return null;
            const Icon = CitadelIcons[kind];
            return (
              <li key={kind + row.id} className="flex items-center gap-3 py-2">
                <Icon aria-hidden="true" className="size-4 text-muted-foreground" />
                <span className="min-w-0 flex-1 truncate text-sm">
                  {row.name}{' '}
                  <span className="text-xs text-muted-foreground">
                    · {kind === 'SwarmService' ? 'Swarm Service' : kind} · {row.count}{' '}
                    {row.count === 1 ? 'override' : 'overrides'}
                  </span>
                </span>
                <Button
                  size="sm"
                  variant="ghost"
                  aria-label={'Edit overrides for ' + row.name}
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
          <DialogContent className="max-h-[90dvh] overflow-y-auto sm:max-w-3xl">
            <DialogHeader>
              <DialogTitle icon={CitadelIcons.Platform}>
                {dialog.name ? 'Edit overrides · ' + dialog.name : 'Add workload override'}
              </DialogTitle>
              <DialogDescription>Explicit settings apply to this workload on its current Platform.</DialogDescription>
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
              <OverrideEditor
                key={dialog.kind + dialog.id}
                id={platformId}
                resourceId={dialog.id}
                kind={dialog.kind}
                capacity={capacity}
                swarm={swarm}
                close={() => setDialog(undefined)}
              />
            )}
          </DialogContent>
        )}
      </Dialog>
    </DetailSection>
  );
}

type Metric = 'cpu' | 'memory';
type Target = { id: string; resourceId: string; kind: Workload };
type EditorProps = Target & { swarm: boolean; capacity?: HostCapacity; close: () => void };
const choices = ['Inherit', 'On', 'Off'] as const;
type Choice = (typeof choices)[number];
const metrics: Metric[] = ['cpu', 'memory'];

function platformLimit(policy: PlatformWorkloadPolicy, metric: Metric) {
  return policy.restrictLimits ? ((metric === 'cpu' ? policy.maxNanoCpus : policy.maxMemoryBytes) ?? null) : null;
}

function formatLimit(value: number | null, metric: Metric) {
  if (value == null) return 'No ceiling';
  return metric === 'cpu' ? `${value / 1e9} cores` : `${value / 1048576} MiB`;
}

export function ceilingText(policy: PlatformWorkloadPolicy, metric: Metric) {
  return formatLimit(platformLimit(policy, metric), metric);
}

function OverrideEditor({ id, resourceId, kind, swarm, capacity, close }: EditorProps) {
  const params = { id, resourceId, kind };
  const query = useRead('getWorkloadOverrides', params);
  const [reset, setReset] = useState(0);
  if (!query.data || (query.isError && !canShowCachedResource(query.error)))
    return <p role="status">{query.isError ? requestErrorMessage(query.error) : 'Loading protections…'}</p>;
  return (
    <OverrideDraft
      key={JSON.stringify([reset, query.data.data.canEdit, query.data.data.canReset])}
      initial={query.data.data}
      params={params}
      capacity={capacity}
      close={close}
      swarm={swarm}
      reload={async () => {
        const result = await query.refetch();
        if (result.isSuccess) setReset((v) => v + 1);
      }}
    />
  );
}

function OverrideDraft({
  initial,
  params,
  swarm,
  capacity,
  close,
  reload,
}: {
  initial: WorkloadOverridesView;
  params: Target;
  swarm: boolean;
  capacity?: HostCapacity;
  close: () => void;
  reload: () => Promise<void>;
}) {
  const queryClient = useQueryClient();
  const [saved, setSaved] = useState(initial);
  const [draft, setDraft] = useState<WorkloadOverrides>(saved.overrides);
  const [reason, setReason] = useState('');
  const mutation = useMutate('replaceWorkloadOverrides', {
    onSuccess: () => {
      close();
      queryClient.removeQueries({ queryKey: ['getWorkloadOverrides', params], exact: true });
      for (const resource of [
        'getWorkloadProtections',
        'getWorkloadOverrides',
        'listPlatformWorkloadOverrides',
        'getPlatformSecurity',
        'getPlatformFindings',
      ]) {
        void queryClient.invalidateQueries({ queryKey: [resource, { id: params.id }] });
      }
      for (const [ResourceType, ResourceId] of [
        ['Platform', params.id],
        [params.kind, params.resourceId],
      ]) {
        void queryClient.invalidateQueries({ queryKey: ['listActivities', { query: { ResourceType, ResourceId } }] });
      }
    },
  });
  const base = saved.platform;
  const changes: string[] = [];
  let relaxed = false;
  const limits = (value: WorkloadOverrides): PlatformWorkloadPolicy => ({
    ...base,
    restrictLimits: true,
    maxNanoCpus: value.cpu?.state === 'On' ? value.cpu.maximum : null,
    maxMemoryBytes: value.memory?.state === 'On' ? value.memory.maximum : null,
  });
  const errors = limitCeilingErrors(limits(draft), limits(saved.overrides), capacity);
  const invalid =
    !!(errors.cpu || errors.memory) ||
    metrics.some((metric) => draft[metric]?.state === 'On' && !Number.isSafeInteger(draft[metric]?.maximum));
  const effective = (settings: WorkloadOverrides, metric: Metric) => {
    const value = settings[metric];
    return value?.state === 'On' ? value.maximum : value?.state === 'Off' ? null : platformLimit(base, metric);
  };
  for (const group of protectionGroups)
    for (const rule of group.rules) {
      const before = saved.overrides.protections?.[rule] ?? 'Inherit';
      const after = draft.protections?.[rule] ?? 'Inherit';
      if (before === after) continue;
      changes.push(`${rules[rule]} · ${before} → ${after}`);
      const inherited = base.protections.includes(rule);
      relaxed ||=
        (before === 'On' || (before === 'Inherit' && inherited)) &&
        (after === 'Off' || (after === 'Inherit' && !inherited));
    }
  for (const metric of metrics) {
    const value = draft[metric],
      old = saved.overrides[metric];
    const before = effective(saved.overrides, metric),
      after = effective(draft, metric);
    if (value?.state === old?.state && before === after) continue;
    changes.push(
      `${metric === 'cpu' ? 'CPU' : 'Memory'} · ${old?.state ?? 'Inherit'} (${formatLimit(before, metric)}) → ${value?.state ?? 'Inherit'} (${formatLimit(after, metric)})`,
    );
    relaxed ||= before !== null && (after === null || after > before);
  }
  const outdated = saved.revision !== initial.revision;
  if (outdated && !changes.length) {
    setSaved(initial);
    setDraft(initial.overrides);
    setReason('');
  }
  function control(label: string, value: Choice, onChange: (choice: Choice) => void, id: string) {
    const permitted = saved.canEdit ? choices : choices.filter((choice) => choice === 'Inherit' || choice === value);
    return (
      <SegmentedControl
        id={id}
        aria-label={label}
        value={value}
        onValueChange={(v) => onChange(v as Choice)}
        options={permitted.map((v) => ({ value: v, label: v }))}
      />
    );
  }
  return (
    <div className="space-y-4">
      {base.mode === 'Disabled' && (
        <p className="text-sm text-muted-foreground">
          Configurable protections are inactive while Platform security is disabled.
        </p>
      )}
      {params.kind === 'Stack' && (
        <p className="text-sm">This applies to every service in this Stack, including any added later.</p>
      )}
      {protectionGroups.map((group) => (
        <section key={group.title}>
          <h3 className="mb-1 text-sm font-medium">{group.title}</h3>
          <div className="divide-y rounded-md border px-3">
            {group.rules.map((rule) => {
              const inherited = base.protections.includes(rule) ? 'On' : 'Off';
              const choice = draft.protections?.[rule] ?? 'Inherit';
              return (
                <SecurityRuleRow
                  key={rule}
                  label={rules[rule]}
                  description={[
                    ruleDescriptions[rule],
                    rule === lockedProtection
                      ? undefined
                      : `Platform ${inherited} · Effective ${choice === 'Inherit' ? inherited : choice}`,
                  ]
                    .filter(Boolean)
                    .join(' ')}
                  readOnly={rule === lockedProtection}>
                  {(id) =>
                    rule === lockedProtection ? (
                      <span className="text-xs">Locked</span>
                    ) : (
                      control(
                        rules[rule],
                        choice,
                        (v) => {
                          const protections = { ...draft.protections };
                          if (v === 'Inherit') delete protections[rule];
                          else protections[rule] = v === 'On' ? RuleChoice.On : RuleChoice.Off;
                          setDraft({ ...draft, protections });
                        },
                        id,
                      )
                    )
                  }
                </SecurityRuleRow>
              );
            })}
          </div>
        </section>
      ))}
      {swarm &&
        params.kind === 'Stack' &&
        (draft.protections?.NoNewPrivileges ??
          (base.protections.includes(PlatformProtection.NoNewPrivileges) ? 'On' : 'Off')) === 'On' && (
          <p className="text-sm text-muted-foreground">
            Docker stack deploy cannot apply no-new-privileges to Swarm Stacks.
          </p>
        )}
      <section>
        <h3 className="mb-1 text-sm font-medium">CPU and memory limits</h3>
        <div className="divide-y rounded-md border px-3">
          {metrics.map((metric) => {
            const setting = draft[metric],
              label = metric === 'cpu' ? 'CPU' : 'Memory';
            return (
              <div key={metric} className="pb-2">
                <SecurityRuleRow
                  label={label}
                  description={`Platform ${ceilingText(base, metric)} · Effective ${formatLimit(effective(draft, metric), metric)}`}>
                  {(id) =>
                    control(
                      label,
                      setting?.state ?? 'Inherit',
                      (v) => {
                        const next = { ...draft };
                        if (v === 'Inherit') delete next[metric];
                        else
                          next[metric] =
                            v === 'Off' ? { state: 'Off' } : { state: 'On', maximum: platformLimit(base, metric) ?? 0 };
                        setDraft(next);
                      },
                      id,
                    )
                  }
                </SecurityRuleRow>
                {setting?.state === 'On' && saved.canEdit && (
                  <ResourceLimitInput
                    metric={metric === 'cpu' ? 'Cpu' : 'Memory'}
                    error={errors[metric] || undefined}
                    required
                    value={setting.maximum || null}
                    onChange={(v) => setDraft({ ...draft, [metric]: { state: 'On', maximum: v ?? 0 } })}
                  />
                )}
              </div>
            );
          })}
        </div>
      </section>
      {changes.length > 0 && (
        <div className="space-y-2">
          <ul className="list-disc pl-5 text-xs">
            {changes.map((change) => (
              <li key={change}>{change}</li>
            ))}
          </ul>
          {relaxed && (
            <p className="text-sm">
              This relaxation applies to the whole workload, including future configuration changes.
            </p>
          )}
          <label className="block text-sm" htmlFor="override-reason">
            Reason {relaxed ? '(required)' : '(optional)'}
          </label>
          <Input id="override-reason" maxLength={500} value={reason} onChange={(e) => setReason(e.target.value)} />
        </div>
      )}
      {(mutation.error || outdated) && (
        <div role="alert" className="text-sm">
          {outdated
            ? 'The policy changed while you were editing. Reload to review the latest settings.'
            : requestErrorMessage(mutation.error)}{' '}
          <Button variant="link" onClick={reload}>
            Reload current policy
          </Button>
        </div>
      )}
      <DialogFooter>
        <Button variant="ghost" disabled={!saved.canReset} onClick={() => setDraft({})}>
          Reset all to inherited
        </Button>
        <Button variant="outline" onClick={close}>
          Cancel
        </Button>
        <Button
          disabled={
            (!saved.canEdit && !saved.canReset) ||
            outdated ||
            !changes.length ||
            invalid ||
            (relaxed && !reason.trim()) ||
            mutation.isPending
          }
          onClick={() =>
            mutation.mutate({ ...params, data: { revision: saved.revision, overrides: draft, reason: reason.trim() } })
          }>
          Save overrides
        </Button>
      </DialogFooter>
    </div>
  );
}
