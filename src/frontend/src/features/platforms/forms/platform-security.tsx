import { useExpiryClock } from './use-expiry-clock';
import { LimitExceptions, exceptionLimit } from './limit-exceptions';
import { HostUpdatesSection, useHostUpdates } from './host-updates';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useState } from 'react';
import { BookOpen, ClipboardList, CornerDownRight, ScanSearch, Server, ShieldCheck, ShieldOff } from 'lucide-react';
import { StateBadge } from '@/components/custom/state-badge';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { DetailSection } from '@/components/custom/resource-detail';
import { Link } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import {
  PlatformPolicyMode,
  PlatformProtection,
  type PlatformSecurityView,
  type PlatformView,
  type PlatformWorkloadPolicy,
} from '@/api/generated/api.types';
import { useRead, useMutate } from '@/lib/hooks';
import { AlertMessage } from '@/components/custom/alert-message';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { ResourceLimitInput, SecurityRuleRow } from './security-fields';
import { Switch } from '@/components/ui/switch';
import { DescribedSelect, type DescribedOption } from '@/components/custom/described-select';
import Loader from '@/components/ui/loader';
import { Timestamp } from '@/components/custom/timestamp';
import { cn } from '@/lib/utils';

const rules: Record<PlatformProtection, string> = {
  Privileged: 'Block privileged execution',
  EngineControlMount: 'Block engine-control mounts',
  HostNamespaces: 'Isolate host namespaces',
  HostDevices: 'Block host devices',
  HostStorage: 'Restrict host storage',
  AdditionalCapabilities: 'Block added Linux capabilities',
  ConfinementOverride: 'Keep runtime confinement',
  NoNewPrivileges: 'Require no-new-privileges',
  NonRoot: 'Require a non-root user',
  ReadOnlyRoot: 'Require a read-only root filesystem',
  UnsafeSysctls: 'Restrict unsafe sysctls',
};

const ruleDescriptions: Partial<Record<PlatformProtection, string>> = {
  EngineControlMount: 'Protects access to the Docker engine socket.',
  HostStorage: 'Covers bind mounts and inherited mounts.',
  HostNamespaces: 'Also covers namespaces of other containers.',
  UnsafeSysctls: 'Allows only supported namespaced kernel settings.',
  ConfinementOverride: 'Covers seccomp, AppArmor and SELinux overrides.',
  NoNewPrivileges: 'Stops processes gaining privileges through setuid binaries.',
  NonRoot: 'The user must be a numeric UID other than 0.',
};

const lockedProtection = PlatformProtection.EngineControlMount;
const configurableRules = Object.values(PlatformProtection).filter((rule) => rule !== lockedProtection);
const baselines = [
  { value: 'standard', label: 'Standard' },
  { value: 'strict', label: 'Strict' },
] as const;

const protectionGroups = [
  {
    title: 'Host access',
    rules: [
      PlatformProtection.EngineControlMount,
      PlatformProtection.HostStorage,
      PlatformProtection.HostDevices,
      PlatformProtection.HostNamespaces,
      PlatformProtection.UnsafeSysctls,
    ],
  },
  {
    title: 'Container privileges',
    rules: [
      PlatformProtection.Privileged,
      PlatformProtection.AdditionalCapabilities,
      PlatformProtection.ConfinementOverride,
      PlatformProtection.NoNewPrivileges,
      PlatformProtection.NonRoot,
      PlatformProtection.ReadOnlyRoot,
    ],
  },
] as const satisfies readonly { title: string; rules: readonly PlatformProtection[] }[];

const modeDescription: Record<PlatformPolicyMode, string> = {
  Enforced: 'Blocks operations that violate a protection.',
  Evaluate: 'Reports configurable rule violations during workload operations.',
  Disabled: 'Skips configurable rules. Engine sockets and protected Citadel storage stay restricted.',
};

const modeOptions: DescribedOption<PlatformPolicyMode>[] = [
  {
    value: PlatformPolicyMode.Evaluate,
    label: 'Evaluate',
    icon: ScanSearch,
    description:
      'Checks the workload, records any policy violations, and lets the operation proceed. Use this to see what Enforced would block.',
  },
  {
    value: PlatformPolicyMode.Enforced,
    label: 'Enforced',
    icon: ShieldCheck,
    description:
      'Checks the workload and blocks the operation if it violates a rule. A valid exception can allow a specific workload to exceed a limit.',
  },
  {
    value: PlatformPolicyMode.Disabled,
    label: 'Disabled',
    icon: ShieldOff,
    description:
      'Skips the configurable policy checks. Ordinary permissions and built-in safeguards, such as protection for the Docker socket and Citadel’s own storage, still apply.',
  },
];

type WorkloadKind = 'Deployment' | 'Stack' | 'SwarmService';

const awaitingCheck = (count: number) =>
  `Awaiting a full check against the current policy for ${count} ${count === 1 ? 'workload' : 'workloads'}.`;

export function PlatformProtectionSummary({
  platformId,
  kind,
  resourceId,
  limits,
}: {
  platformId?: string | null;
  kind: WorkloadKind;
  resourceId?: string;
  limits?: { cpuCores: number; memoryMiB: number };
}) {
  const formatDateTime = useProfileDateTimeFormatter();
  const id = platformId ?? '';
  const platform = useRead('getPlatformSecurity', { id }, { enabled: !!id && !resourceId });
  const workload = useRead(
    'getWorkloadProtections',
    { id, kind, resourceId: resourceId ?? '' },
    { enabled: !!id && !!resourceId },
  );
  const isLoading = resourceId ? workload.isLoading : platform.isLoading;

  const policy = resourceId ? workload.data?.data?.policy : platform.data?.data?.policy;
  const grants = workload.data?.data?.exceptions ?? [];
  const now = useExpiryClock(grants.map((grant) => Date.parse(grant.expiresAt ?? '')));
  if (!platformId) return null;
  const activeGrants = grants.filter(
    (grant) => !grant.revokedAt && (!grant.expiresAt || Date.parse(grant.expiresAt) > now),
  );
  const violations: string[] = [];
  if (limits && policy?.restrictLimits && policy.mode !== 'Disabled') {
    for (const [metric, base, scale, unit, value] of [
      ['Cpu', policy.maxNanoCpus, 1e9, 'cores', limits.cpuCores],
      ['Memory', policy.maxMemoryBytes, 1048576, 'MiB', limits.memoryMiB],
    ] as const) {
      if (!base) continue;
      const maximum =
        activeGrants.reduce(
          (bound, grant) => (grant.metric === metric && !grant.service ? Math.max(bound, grant.maximum ?? 0) : bound),
          base,
        ) / scale;
      if (!(value > 0 && value <= maximum))
        violations.push(metric + ' limit: choose a finite value of ' + maximum + ' ' + unit + ' or less.');
    }
  }
  return (
    <>
      {violations.length > 0 && (
        <AlertMessage type="warning" title="Resource limits">
          {violations.map((reason) => (
            <p key={reason}>{reason}</p>
          ))}
        </AlertMessage>
      )}
      <details className="rounded-md border px-4 py-3 text-sm">
        <summary className="cursor-pointer">
          Platform protections · {policy?.mode ?? (isLoading ? 'Loading…' : 'Unavailable')}
        </summary>
        {policy && (
          <div className="mt-3 space-y-2">
            <ul className="list-disc space-y-1 ps-5">
              {policy.protections.map((rule) => (
                <li key={rule}>{rules[rule]}</li>
              ))}
            </ul>
            {policy.restrictLimits && (
              <p>
                {[
                  policy.maxNanoCpus && policy.maxNanoCpus / 1e9 + ' CPU cores',
                  policy.maxMemoryBytes && policy.maxMemoryBytes / 1048576 + ' MiB',
                ]
                  .filter(Boolean)
                  .join(' · ')}{' '}
                Platform default per container
              </p>
            )}
            {activeGrants.map((grant) => (
              <p key={grant.id}>
                Approved · {exceptionLimit(grant)}
                {grant.service && ' for ' + grant.service}
                {grant.expiresAt && (
                  <>
                    {' '}
                    · Expires <Timestamp value={grant.expiresAt} formatDateTime={formatDateTime} />
                  </>
                )}
              </p>
            ))}
            {!resourceId && (
              <Link className="text-primary underline" to={'/platforms/edit/' + platformId + '#security'}>
                View Platform protections
              </Link>
            )}
          </div>
        )}
      </details>
    </>
  );
}

const groupHeadingClassName = 'mb-2 text-2xs font-medium uppercase tracking-wide text-muted-foreground';
const ruleListClassName = 'divide-y overflow-hidden rounded-md border';
const ruleRowClassName = 'px-3 py-2.5';

function Protections({
  platformId,
  settings,
  swarm,
}: {
  platformId: string;
  settings: PlatformSecurityView;
  swarm: boolean;
}) {
  const formatDateTime = useProfileDateTimeFormatter();
  const client = useQueryClient();
  const [draft, setDraft] = useState<{ policy: PlatformWorkloadPolicy; revision: number }>();
  const { mutate, error, isPending } = useMutate('replacePlatformPolicy', {
    onSuccess: (response) => {
      client.setQueryData(['getPlatformSecurity', { id: platformId }], response);
      setDraft(undefined);
    },
  });
  const policy = draft?.policy ?? settings.policy;
  const change = (patch: Partial<PlatformWorkloadPolicy>) =>
    setDraft({ policy: { ...policy, ...patch }, revision: draft?.revision ?? settings.revision });
  const strict = configurableRules.filter((rule) => !swarm || rule !== PlatformProtection.NoNewPrivileges);
  const standard = strict.filter(
    (rule) => rule !== PlatformProtection.NonRoot && rule !== PlatformProtection.ReadOnlyRoot,
  );
  const matches = (rules: PlatformProtection[]) =>
    configurableRules.every((rule) => policy.protections.includes(rule) === rules.includes(rule));
  const baseline = matches(standard) ? 'standard' : matches(strict) ? 'strict' : '';
  const selectedMode = modeOptions.find((option) => option.value === policy.mode);
  const locked = !settings.canManage || isPending;
  return (
    <DetailSection
      title="Workload protections"
      icon={ShieldCheck}
      actions={
        <div className="flex flex-wrap items-center justify-end gap-x-4 gap-y-2">
          <div className="flex items-center gap-2">
            <span aria-hidden="true" className="text-xs text-muted-foreground">
              Policy mode
            </span>
            <DescribedSelect
              value={policy.mode}
              onValueChange={(mode) => change({ mode })}
              options={modeOptions}
              disabled={locked}
              aria-label="Policy mode"
              aria-describedby="platform-security-mode-description"
              className="w-36 shadow-none"
              contentClassName="w-96"
              align="end"
            />
          </div>
          <div className="flex items-center gap-2">
            <span id="security-baseline-label" className="text-xs text-muted-foreground">
              Baseline
            </span>
            {!baseline && <StateBadge value="Custom" tone="neutral" className="font-normal" />}
            <SegmentedControl
              aria-labelledby="security-baseline-label"
              options={baselines}
              value={baseline}
              disabled={locked}
              onValueChange={(value) =>
                change({ protections: [lockedProtection, ...(value === 'strict' ? strict : standard)] })
              }
            />
          </div>
        </div>
      }
      footer={
        <div className="flex flex-wrap items-center justify-between gap-3">
          <p className="text-xs text-muted-foreground">
            Changes apply to subsequent workload operations.
            {settings.changedAt && (
              <>
                {' · '}Last changed{' '}
                <Timestamp value={settings.changedAt} formatDateTime={formatDateTime} className="text-xs" />
              </>
            )}
          </p>
          {settings.canManage && (
            <div className="flex flex-wrap items-center gap-2">
              {draft && (
                <Button
                  variant="outline"
                  className="font-normal"
                  disabled={isPending}
                  onClick={() => setDraft(undefined)}>
                  Discard changes
                </Button>
              )}
              <Button
                disabled={!draft || isPending || draft.revision !== settings.revision}
                onClick={() => draft && mutate({ id: platformId, data: draft })}>
                Save protections
              </Button>
            </div>
          )}
        </div>
      }>
      <fieldset disabled={locked} className="min-w-0 space-y-5">
        <p id="platform-security-mode-description" className="sr-only">
          {selectedMode?.description ?? modeDescription[policy.mode]}
        </p>
        <p className="text-xs text-muted-foreground">
          The Strict baseline also requires a non-root user and a read-only root filesystem.
        </p>
        {protectionGroups.map((group) => (
          <fieldset key={group.title} className="min-w-0">
            <legend className={groupHeadingClassName}>{group.title}</legend>
            <div className={ruleListClassName}>
              {group.rules.map((rule) => (
                <SecurityRuleRow
                  key={rule}
                  label={rules[rule]}
                  description={ruleDescriptions[rule]}
                  className={cn(ruleRowClassName, rule === lockedProtection && 'bg-muted/40')}>
                  {(id, descriptionId) =>
                    rule === lockedProtection ? (
                      <StateBadge value="Always on" tone="neutral" className="shrink-0 font-normal" />
                    ) : (
                      <Switch
                        id={id}
                        aria-describedby={descriptionId}
                        className="shrink-0"
                        checked={policy.protections.includes(rule)}
                        onCheckedChange={(enabled) =>
                          change({
                            protections: enabled
                              ? [...policy.protections, rule]
                              : policy.protections.filter((current) => current !== rule),
                          })
                        }
                      />
                    )
                  }
                </SecurityRuleRow>
              ))}
            </div>
          </fieldset>
        ))}
        {swarm &&
          policy.mode === PlatformPolicyMode.Enforced &&
          policy.protections.includes(PlatformProtection.NoNewPrivileges) && (
            <AlertMessage type="warning" title="Swarm Stack support">
              Requiring no-new-privileges in Enforced mode blocks Swarm Stack applies. Docker stack deploy cannot apply
              this setting.
            </AlertMessage>
          )}
        <fieldset className="min-w-0">
          <legend className={groupHeadingClassName}>Resource governance</legend>
          <div className={ruleListClassName}>
            <SecurityRuleRow
              label="Restrict resource limits"
              description="Set per-container CPU or memory ceilings. Approved exceptions can raise them for specific workloads."
              className={ruleRowClassName}>
              {(id, descriptionId) => (
                <Switch
                  id={id}
                  aria-describedby={descriptionId}
                  className="shrink-0"
                  checked={policy.restrictLimits}
                  onCheckedChange={(restrictLimits) => change({ restrictLimits })}
                />
              )}
            </SecurityRuleRow>
            {policy.restrictLimits && (
              <div className="flex flex-wrap gap-4 px-3 py-3">
                <ResourceLimitInput
                  metric="Cpu"
                  value={policy.maxNanoCpus}
                  onChange={(maxNanoCpus) => change({ maxNanoCpus })}
                />
                <ResourceLimitInput
                  metric="Memory"
                  value={policy.maxMemoryBytes}
                  onChange={(maxMemoryBytes) => change({ maxMemoryBytes })}
                />
              </div>
            )}
          </div>
        </fieldset>
      </fieldset>
      {draft && draft.revision !== settings.revision && (
        <AlertMessage type="warning" title="The Platform policy changed">
          Discard your draft to review the latest settings.
        </AlertMessage>
      )}
      {error && (
        <AlertMessage type="error" title="Could not save protections">
          {error.message}
        </AlertMessage>
      )}
    </DetailSection>
  );
}

const reasonToken = /(--[a-z][\w-]*(?:=[\w:.\-/]+)?|\b[A-Z][a-z]+(?:[A-Z][a-z]+)+\b)/g;

function FindingReason({ reason }: { reason: string }) {
  return (
    <>
      {reason.split(reasonToken).map((part, index) =>
        index % 2 ? (
          <code key={index} className="rounded-sm bg-muted px-1 font-mono text-[0.9em] break-all">
            {part}
          </code>
        ) : (
          part
        ),
      )}
    </>
  );
}

const workloadRoute = (type: string) =>
  type === 'Deployment' ? 'deployments' : type === 'Stack' ? 'stacks' : 'swarm-services';

function PolicyFindings({
  query,
  revision,
}: {
  query: ReturnType<typeof useRead<'getPlatformFindings'>>;
  revision?: number;
}) {
  const formatDateTime = useProfileDateTimeFormatter();
  const findings = query.isError ? undefined : query.data?.data;
  const count = findings?.items.length ?? 0;
  return (
    <DetailSection
      title="Policy findings"
      icon={ClipboardList}
      actions={
        findings &&
        count > 0 && (
          <span className="text-xs text-muted-foreground">
            {count}
            {findings.truncated ? '+' : ''} {count === 1 ? 'workload' : 'workloads'}
            {revision != null && ` · Policy revision ${revision}`}
          </span>
        )
      }>
      {query.isLoading ? (
        <Loader />
      ) : !findings ? (
        <AlertMessage title="Policy findings unavailable" type="error">
          {query.error?.message}
        </AlertMessage>
      ) : count === 0 ? (
        <div className="flex items-start gap-2.5 rounded-md bg-muted/40 p-3">
          <ClipboardList aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
          <div className="space-y-0.5">
            <p className="text-sm">No recorded findings</p>
            <p className="text-xs text-muted-foreground">
              {findings.unevaluated
                ? awaitingCheck(findings.unevaluated)
                : 'Based on the latest checks for workloads you can view.'}
            </p>
          </div>
        </div>
      ) : (
        <ul className="space-y-2">
          {findings.items.map((row) => (
            <li key={row.resourceType + row.resourceId} className="space-y-2 rounded-md border bg-muted/30 p-3 text-sm">
              <div className="flex flex-wrap items-center gap-2">
                <Link
                  className="font-medium text-primary hover:underline"
                  to={'/' + workloadRoute(row.resourceType) + '/edit/' + row.resourceId}>
                  {row.name}
                </Link>
                <StateBadge
                  value={`${row.reasons.length} ${row.reasons.length === 1 ? 'violation' : 'violations'}`}
                  tone="warning"
                  className="font-normal"
                />
                {(row.mixedRevisions || (revision != null && revision !== row.revision)) && (
                  <StateBadge
                    value={
                      row.mixedRevisions
                        ? 'Checked across multiple policy revisions'
                        : `Checked at revision ${row.revision}`
                    }
                    tone="neutral"
                    className="font-normal"
                  />
                )}
                <span className="ml-auto text-xs text-muted-foreground">
                  {row.mixedRevisions && 'Latest check '}
                  <Timestamp value={row.evaluatedAt} formatDateTime={formatDateTime} />
                </span>
              </div>
              <ul className="space-y-1.5">
                {row.reasons.map((reason) => (
                  <li key={reason} className="flex items-start gap-2 text-xs leading-relaxed">
                    <CornerDownRight aria-hidden="true" className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" />
                    <span className="min-w-0">
                      <FindingReason reason={reason} />
                    </span>
                  </li>
                ))}
              </ul>
            </li>
          ))}
        </ul>
      )}
      {!!findings?.unevaluated && count > 0 && (
        <p className="text-xs text-muted-foreground">{awaitingCheck(findings.unevaluated)}</p>
      )}
      {findings?.truncated && (
        <p className="text-xs text-muted-foreground">Showing the latest 50 affected workloads.</p>
      )}
    </DetailSection>
  );
}

export function PlatformSecurityCount({ resource }: { resource: PlatformView }) {
  const { data } = useRead('getPlatformFindings', { id: resource.id });
  const findings = data?.data;
  const count = findings?.items.length;
  if (!count) return null;
  return (
    <Badge variant="secondary" className="tabular-nums">
      {count}
      {findings.truncated && '+'}
      <span className="sr-only"> {count === 1 ? 'workload' : 'workloads'} with policy findings</span>
    </Badge>
  );
}

const supportTone = (value?: boolean | null) => (value == null ? 'unknown' : value ? 'success' : 'warning');
const supportLabel = (value?: boolean | null) => (value == null ? 'Unknown' : value ? 'Supported' : 'Unsupported');

export function PlatformSecurityTab({ platform, canCheck }: { platform: PlatformView; canCheck: boolean }) {
  const query = useRead('getPlatformSecurity', { id: platform.id });
  const findings = useRead('getPlatformFindings', { id: platform.id });
  const hostUpdates = useHostUpdates(platform);
  const formatDateTime = useProfileDateTimeFormatter();
  const descriptor = platform.platformDescriptor;
  const info = descriptor?.$type === 'Docker' || descriptor?.$type === 'DockerSwarm' ? descriptor.security : undefined;
  const securityOptions = info?.securityOptions;
  const reportedOption = (name: string) =>
    securityOptions == null
      ? 'Unknown'
      : securityOptions.some((option) => option.split(',').includes('name=' + name))
        ? 'Reported'
        : 'Not reported';
  const recordedAt = descriptor && descriptor.$type !== 'Kubernetes' ? descriptor.securityObservedAt : undefined;
  const swarm = descriptor?.$type === 'DockerSwarm';
  return (
    <div className="@container space-y-4">
      <div className="grid items-start gap-4 @min-[54rem]:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
        <div className="min-w-0 space-y-4">
          <PolicyFindings query={findings} revision={query.data?.data?.revision} />
          {query.isLoading ? (
            <Loader />
          ) : query.data?.data ? (
            <>
              <Protections key={platform.id} platformId={platform.id} settings={query.data.data} swarm={swarm} />
              {query.data.data.canManage && (
                <LimitExceptions key={platform.id} platformId={platform.id} swarm={swarm} />
              )}
            </>
          ) : (
            <AlertMessage title="Platform protections unavailable" type="error">
              {query.error?.message}
            </AlertMessage>
          )}
        </div>
        <div className="min-w-0 space-y-4">
          <HostUpdatesSection platform={platform} canCheck={canCheck} updates={hostUpdates} />
          <DetailSection
            title="Host & daemon"
            icon={Server}
            footer={
              <div className="space-y-1 text-xs text-muted-foreground">
                <p>
                  Snapshot recorded{': '}
                  {recordedAt ? (
                    <Timestamp value={recordedAt} formatDateTime={formatDateTime} className="text-xs" />
                  ) : (
                    'at an unknown time'
                  )}
                </p>
                <a
                  className="inline-flex items-center gap-1 font-medium text-primary hover:underline"
                  href="https://docs.citadelplane.com/resources/platforms/security/"
                  target="_blank"
                  rel="noreferrer">
                  <BookOpen className="size-3.5" aria-hidden="true" /> Platform security guide
                </a>
              </div>
            }>
            <dl className="divide-y text-sm">
              {Object.entries({
                Connector: platform.connectorType,
                'Rootless daemon': reportedOption('rootless'),
                'User namespaces': reportedOption('userns'),
                'Engine version': platform.serverVersion,
                'Kernel version': info?.kernelVersion,
                Cgroups: [info?.cgroupVersion, info?.cgroupDriver].filter(Boolean).join(' · ') || 'Unknown',
                'CPU quota': (
                  <StateBadge
                    value={supportLabel(info?.cpuCfsQuota)}
                    tone={supportTone(info?.cpuCfsQuota)}
                    className="font-normal"
                  />
                ),
                'Memory limit': (
                  <StateBadge
                    value={supportLabel(info?.memoryLimit)}
                    tone={supportTone(info?.memoryLimit)}
                    className="font-normal"
                  />
                ),
                'Security options': info?.securityOptions?.join(', ') ?? 'Unknown',
                'Authorization plugins': info?.authorizationPlugins?.join(', ') ?? 'Unknown',
              }).map(([label, value]) => (
                <div
                  key={label}
                  className="grid grid-cols-[minmax(0,5fr)_minmax(0,6fr)] items-center gap-2 py-1.5 first:pt-0 last:pb-0">
                  <dt className="text-muted-foreground">{label}</dt>
                  <dd className="min-w-0 text-end [overflow-wrap:anywhere]">
                    {value === '' ? 'None reported' : (value ?? 'Unknown')}
                  </dd>
                </div>
              ))}
            </dl>
          </DetailSection>
        </div>
      </div>
    </div>
  );
}
