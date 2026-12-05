import { useExpiryClock } from './use-expiry-clock';
import { LimitExceptions, exceptionLimit } from './limit-exceptions';
import { HostUpdatesSection, useHostUpdates } from './host-updates';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useState } from 'react';
import { BookOpen, ClipboardList, ScanSearch, Server, ShieldCheck, ShieldOff } from 'lucide-react';
import { StateBadge } from '@/components/custom/state-badge';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { DetailSection } from '@/components/custom/resource-detail';
import { Link } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import {
  PlatformPolicyMode,
  PlatformProtection,
  type PlatformFindings,
  type PlatformSecurityView,
  type PlatformView,
  type PlatformWorkloadPolicy,
} from '@/api/generated/api.types';
import { useRead, useMutate } from '@/lib/hooks';
import { AlertMessage } from '@/components/custom/alert-message';
import { Button } from '@/components/ui/button';
import { ResourceLimitInput, SecurityRuleRow } from './security-fields';
import { Switch } from '@/components/ui/switch';
import { DescribedSelect, type DescribedOption } from '@/components/custom/described-select';
import Loader from '@/components/ui/loader';
import { Timestamp } from '@/components/custom/timestamp';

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
  return (
    <DetailSection
      title="Workload protections"
      icon={ShieldCheck}
      actions={
        <div className="flex items-center gap-2">
          <span aria-hidden="true" className="text-xs text-muted-foreground">
            Policy mode
          </span>
          <DescribedSelect
            value={policy.mode}
            onValueChange={(mode) => change({ mode })}
            options={modeOptions}
            disabled={!settings.canManage || isPending}
            aria-label="Policy mode"
            aria-describedby="platform-security-mode-description"
            className="w-36 shadow-none"
            contentClassName="w-96"
            align="end"
          />
        </div>
      }
      footer={
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="space-y-0.5 text-xs text-muted-foreground">
            <p>Changes apply to subsequent workload operations.</p>
            {settings.changedAt && (
              <p>
                Last changed{' '}
                <Timestamp value={settings.changedAt} formatDateTime={formatDateTime} className="text-xs" />
              </p>
            )}
          </div>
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
      <fieldset disabled={!settings.canManage || isPending} className="@container min-w-0 space-y-4">
        <p id="platform-security-mode-description" className="sr-only">
          {selectedMode?.description ?? modeDescription[policy.mode]}
        </p>
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border bg-muted/30 px-3 py-2.5">
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <span id="security-baseline-label" className="text-sm">
                Security baseline
              </span>
              {!baseline && <StateBadge value="Custom" tone="neutral" className="font-normal" />}
            </div>
            <p className="text-xs text-muted-foreground">
              Strict also requires a non-root user and a read-only root filesystem.
            </p>
          </div>
          <SegmentedControl
            aria-labelledby="security-baseline-label"
            options={baselines}
            value={baseline}
            disabled={!settings.canManage || isPending}
            onValueChange={(value) =>
              change({ protections: [lockedProtection, ...(value === 'strict' ? strict : standard)] })
            }
          />
        </div>
        <div className="grid gap-x-5 gap-y-4 @min-[29rem]:grid-cols-2">
          {protectionGroups.map((group) => (
            <fieldset key={group.title} className="min-w-0">
              <legend className="mb-1 text-xs font-medium text-muted-foreground">{group.title}</legend>
              {group.rules.map((rule) => (
                <SecurityRuleRow key={rule} label={rules[rule]} description={ruleDescriptions[rule]}>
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
            </fieldset>
          ))}
        </div>
        {swarm &&
          policy.mode === PlatformPolicyMode.Enforced &&
          policy.protections.includes(PlatformProtection.NoNewPrivileges) && (
            <AlertMessage type="warning" title="Swarm Stack support">
              Requiring no-new-privileges in Enforced mode blocks Swarm Stack applies. Docker stack deploy cannot apply
              this setting.
            </AlertMessage>
          )}
        <div className="flex items-center justify-between gap-3 border-t pt-4">
          <div>
            <label htmlFor="restrict-limits" className="cursor-pointer text-sm">
              Restrict resource limits
            </label>
            <p id="resource-limit-description" className="text-xs text-muted-foreground">
              Set per-container CPU or memory ceilings. Approved exceptions can raise them for specific workloads.
            </p>
          </div>
          <Switch
            id="restrict-limits"
            aria-describedby="resource-limit-description"
            className="shrink-0"
            checked={policy.restrictLimits}
            onCheckedChange={(restrictLimits) => change({ restrictLimits })}
          />
        </div>
        {policy.restrictLimits && (
          <div className="flex flex-wrap gap-4">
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

function SecurityOverview({
  policy,
  policyLoading,
  findings,
  findingsLoading,
}: {
  policy?: PlatformWorkloadPolicy;
  policyLoading: boolean;
  findings?: PlatformFindings;
  findingsLoading: boolean;
}) {
  const count = policy && configurableRules.filter((rule) => policy.protections.includes(rule)).length;
  const modeTone = policy?.mode === 'Enforced' ? 'success' : policy?.mode === 'Evaluate' ? 'info' : 'neutral';
  const tileHeader = 'flex min-h-6 flex-wrap items-center justify-between gap-1.5';
  const findingCount = findings?.items.length;
  return (
    <section
      aria-label="Platform security overview"
      className="grid gap-px overflow-hidden rounded-lg border bg-border text-sm @min-[40rem]:grid-cols-3">
      <div className="min-w-0 space-y-1.5 bg-sidebar p-3">
        <div className={tileHeader}>
          <h2 className="font-medium">Policy mode</h2>
          <div>
            <StateBadge
              value={policy?.mode ?? (policyLoading ? 'Loading…' : 'Unavailable')}
              tone={policy ? modeTone : 'unknown'}
              className="font-normal"
            />
          </div>
        </div>
        {policy && <div className="text-xs text-muted-foreground">{modeDescription[policy.mode]}</div>}
      </div>
      <div className="min-w-0 space-y-1.5 bg-sidebar p-3">
        <div className={tileHeader}>
          <h2 className="font-medium">Protections</h2>
          <div className="text-xs tabular-nums text-muted-foreground">
            {count == null
              ? policyLoading
                ? 'Loading…'
                : 'Unavailable'
              : `${count} / ${configurableRules.length} enabled`}
          </div>
        </div>
        {count != null && (
          <div className="space-y-1.5 text-xs text-muted-foreground">
            <div
              role="meter"
              aria-label="Enabled configurable protections"
              aria-valuenow={count}
              aria-valuemin={0}
              aria-valuemax={configurableRules.length}
              className="h-1.5 overflow-hidden rounded-full bg-muted">
              <div
                className="h-full rounded-full bg-primary"
                style={{ width: `${(count / configurableRules.length) * 100}%` }}
              />
            </div>
            <span>1 engine-mount rule always on</span>
          </div>
        )}
      </div>
      <div className="min-w-0 space-y-1.5 bg-sidebar p-3">
        <div className={tileHeader}>
          <h2 className="font-medium">Policy findings</h2>
          <div>
            <StateBadge
              value={
                findingCount == null
                  ? findingsLoading
                    ? 'Loading…'
                    : 'Unavailable'
                  : findingCount
                    ? 'Findings recorded'
                    : 'None recorded'
              }
              tone={findingCount ? 'warning' : 'unknown'}
              className="font-normal"
            />
          </div>
        </div>
        {findings && (
          <div className="text-xs text-muted-foreground">
            {findingCount
              ? `${findingCount}${findings.truncated ? '+' : ''} affected workloads`
              : findings.unevaluated > 0
                ? `${findings.unevaluated} awaiting a full check`
                : 'Latest recorded workload checks'}
          </div>
        )}
      </div>
    </section>
  );
}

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
  const observed = (v?: boolean | null) => (v == null ? 'Unknown' : v ? 'Supported' : 'Unsupported');
  return (
    <div className="@container space-y-4">
      <SecurityOverview
        policy={query.data?.data?.policy}
        policyLoading={query.isLoading}
        findings={findings.isError ? undefined : findings.data?.data}
        findingsLoading={findings.isLoading}
      />
      <div className="grid items-start gap-4 @min-[54rem]:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
        <div className="min-w-0">
          {query.isLoading ? (
            <Loader />
          ) : query.data?.data ? (
            <div className="space-y-4">
              <Protections
                key={platform.id}
                platformId={platform.id}
                settings={query.data.data}
                swarm={descriptor?.$type === 'DockerSwarm'}
              />
              {query.data.data.canManage && (
                <LimitExceptions
                  key={platform.id}
                  platformId={platform.id}
                  swarm={descriptor?.$type === 'DockerSwarm'}
                />
              )}
            </div>
          ) : (
            <AlertMessage title="Platform protections unavailable" type="error">
              {query.error?.message}
            </AlertMessage>
          )}
        </div>
        <div className="min-w-0 space-y-3">
          <DetailSection title="Policy findings" icon={ClipboardList}>
            {findings.isLoading ? (
              <Loader />
            ) : findings.isError || !findings.data?.data ? (
              <AlertMessage title="Policy findings unavailable" type="error">
                {findings.error?.message}
              </AlertMessage>
            ) : findings.data.data.items.length === 0 ? (
              <div className="flex items-start gap-2.5 rounded-md bg-muted/40 p-3">
                <ClipboardList aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                <div className="space-y-0.5">
                  <p className="text-sm">No recorded findings</p>
                  <p className="text-xs text-muted-foreground">
                    {findings.data.data.unevaluated
                      ? awaitingCheck(findings.data.data.unevaluated)
                      : 'Based on the latest checks for workloads you can view.'}
                  </p>
                </div>
              </div>
            ) : (
              <ul className="divide-y">
                {findings.data.data.items.map((row) => (
                  <li key={row.resourceType + row.resourceId} className="space-y-1 py-3 text-sm">
                    <Link
                      className="text-primary underline"
                      to={
                        '/' +
                        (row.resourceType === 'Deployment'
                          ? 'deployments'
                          : row.resourceType === 'Stack'
                            ? 'stacks'
                            : 'swarm-services') +
                        '/edit/' +
                        row.resourceId
                      }>
                      {row.name}
                    </Link>
                    <p className="text-xs text-muted-foreground">
                      <Timestamp value={row.evaluatedAt} formatDateTime={formatDateTime} className="text-xs" /> · Policy
                      revision {row.revision}
                      {query.data?.data && query.data.data.revision !== row.revision && ' · Policy has since changed'}
                    </p>
                    <ul className="list-disc ps-5">
                      {row.reasons.map((reason) => (
                        <li key={reason}>{reason}</li>
                      ))}
                    </ul>
                  </li>
                ))}
              </ul>
            )}
            {!!findings.data?.data?.unevaluated && findings.data.data.items.length > 0 && (
              <p className="text-xs text-muted-foreground">{awaitingCheck(findings.data.data.unevaluated)}</p>
            )}
            {findings.data?.data?.truncated && (
              <p className="text-xs text-muted-foreground">Showing the latest 50 affected workloads.</p>
            )}
          </DetailSection>
          <HostUpdatesSection platform={platform} canCheck={canCheck} updates={hostUpdates} />
          <DetailSection
            title="Host & daemon"
            icon={Server}
            footer={
              <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted-foreground">
                <span>
                  Snapshot recorded{' '}
                  {recordedAt ? (
                    <Timestamp value={recordedAt} formatDateTime={formatDateTime} className="text-xs" />
                  ) : (
                    'at an unknown time'
                  )}
                </span>
                <a
                  className="inline-flex items-center gap-1 text-primary hover:underline"
                  href="https://docs.citadelplane.com/resources/platforms/security/">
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
                'CPU quota': observed(info?.cpuCfsQuota),
                'Memory limit': observed(info?.memoryLimit),
                'Security options': info?.securityOptions?.join(', ') ?? 'Unknown',
                'Authorization plugins': info?.authorizationPlugins?.join(', ') ?? 'Unknown',
              }).map(([label, value]) => (
                <div
                  key={label}
                  className="grid grid-cols-[minmax(0,5fr)_minmax(0,6fr)] items-baseline gap-2 py-1.5 first:pt-0 last:pb-0">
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
