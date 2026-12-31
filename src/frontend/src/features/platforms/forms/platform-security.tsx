import { isPlatformPaused } from '@/lib/resource-capabilities';
import { PlatformTransport } from './platform-transport';
import { FindingList } from '@/components/custom/finding-list';
import { OpenWorkload, RuntimeFindings } from './runtime-findings';
import { WorkloadOverridesSection, ceilingText } from './workload-overrides';
import { dockerSecurityOption, HostUpdatesSection, useHostSecurityCount, useHostUpdates } from './host-updates';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { Fragment, useContext, useId, useState, type ReactNode } from 'react';
import {
  ArrowUpRight,
  BookOpen,
  Box,
  Check,
  LockKeyhole,
  Minus,
  ChevronDown,
  ClipboardList,
  Cpu,
  MemoryStick,
  Package,
  ShieldHalf,
  Server,
  Shield,
  ShieldCheck,
  ShieldOff,
} from 'lucide-react';
import { Link } from 'react-router';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { StateBadge } from '@/components/custom/state-badge';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { DetailSection } from '@/components/custom/resource-detail';
import { useQueryClient } from '@tanstack/react-query';
import {
  ActivityResourceType,
  PlatformConnectorType,
  PlatformPolicyMode,
  PlatformProtection,
  type InheritedProtections,
  type PlatformSecurityView,
  type PlatformView,
  type PlatformWorkloadPolicy,
} from '@/api/generated/api.types';
import { useRead, useMutate } from '@/lib/hooks';
import { canShowCachedResource, requestErrorMessage } from '@/lib/request-error';
import { AlertMessage } from '@/components/custom/alert-message';
import { statusBadgeClass } from '@/components/custom/status-tone';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { limitCeilingErrors, ResourceLimitInput, SecurityRuleRow } from './security-fields';
import { lockedProtection, protectionGroups, ruleDescriptions, rules } from './protection-rules';
import { Switch } from '@/components/ui/switch';
import { DescribedSelect, type DescribedOption } from '@/components/custom/described-select';
import Loader from '@/components/ui/loader';
import { Timestamp } from '@/components/custom/timestamp';
import { TargetCell } from '@/components/custom/common';
import { StatusPopover, type StatusAppearance } from '@/components/custom/status-popover';
import { cn } from '@/lib/utils';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';

const configurableRules = Object.values(PlatformProtection).filter((rule) => rule !== lockedProtection);
const baselines = [
  { value: 'standard', label: 'Standard' },
  { value: 'strict', label: 'Strict' },
] as const;

const modeDescription: Record<PlatformPolicyMode, string> = {
  Enforced: 'Blocks operations that violate a protection.',
  Evaluate: 'Policy violations generate warnings. Built-in safeguards can still block operations.',
  Disabled: 'Skips configurable rules and resource limits.',
};

const modeOptions: DescribedOption<PlatformPolicyMode>[] = [
  {
    value: PlatformPolicyMode.Evaluate,
    label: 'Evaluate',
    icon: ShieldHalf,
    description: modeDescription.Evaluate,
  },
  {
    value: PlatformPolicyMode.Enforced,
    label: 'Enforced',
    icon: ShieldCheck,
    description: 'Blocks operations that violate a rule.',
  },
  {
    value: PlatformPolicyMode.Disabled,
    label: 'Disabled',
    icon: ShieldOff,
    description: 'Pauses configurable rules and resource limits. Built-in safeguards still apply.',
  },
];

type WorkloadKind = 'Deployment' | 'Stack' | 'SwarmService';

const incompleteChecks = (count: number) =>
  `${count} ${count === 1 ? 'workload has' : 'workloads have'} no complete check under the current policy. Citadel records findings during actions such as apply or start.`;

export function useWorkloadProtections(platformId: string | null | undefined, kind: WorkloadKind, resourceId?: string) {
  const id = platformId ?? '';
  const platform = useRead('getPlatformSecurity', { id }, { enabled: !!id && !resourceId });
  const workload = useRead(
    'getWorkloadProtections',
    { id, kind, resourceId: resourceId ?? '' },
    { enabled: !!id && !!resourceId },
  );
  const read = resourceId ? workload : platform;
  const policy = canShowCachedResource(read.error) ? read.data?.data?.policy : undefined;
  const settings = resourceId && policy ? workload.data?.data : undefined;
  return { policy, settings, isLoading: read.isLoading, error: read.error };
}

function ProtectionDetails({ settings }: { settings: InheritedProtections }) {
  const { policy, overrides } = settings;
  const disabled = policy.mode === PlatformPolicyMode.Disabled;
  const limits = [
    { metric: 'cpu', Icon: Cpu, label: 'CPU', maximum: policy.maxNanoCpus },
    { metric: 'memory', Icon: MemoryStick, label: 'Memory', maximum: policy.maxMemoryBytes },
  ] as const;
  const visibleLimits = limits.filter(
    ({ metric, maximum }) => overrides?.[metric] || (policy.restrictLimits && maximum),
  );
  if (disabled) {
    const hasOverrides = Object.keys(overrides?.protections ?? {}).length || overrides?.cpu || overrides?.memory;
    return (
      <div className="space-y-1 py-3 text-xs text-muted-foreground">
        <p>Access to engine sockets and protected Citadel storage remains restricted.</p>
        {hasOverrides && <p>Workload overrides are inactive while Platform security is disabled.</p>}
      </div>
    );
  }
  return (
    <>
      {protectionGroups.map((group) => {
        const active = group.rules.filter((rule) => policy.protections.includes(rule));
        const visible = group.rules.filter((rule) => active.includes(rule) || overrides?.protections?.[rule]);
        if (!visible.length) return null;
        return (
          <section className="py-2.5" key={group.title} aria-label={group.title}>
            <h3 className={groupHeadingClassName}>
              {group.title}
              <span className="font-normal tabular-nums text-muted-foreground" aria-label={`${active.length} enabled`}>
                {active.length}
              </span>
            </h3>
            <ul>
              {visible.map((rule) => {
                const enabled = active.includes(rule);
                const Icon = enabled ? Check : Minus;
                const override = overrides?.protections?.[rule];
                const description = ruleDescriptions[rule];
                return (
                  <li key={rule} className={cardRowClassName}>
                    <Icon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
                    {description ? (
                      <Tooltip delayDuration={300}>
                        <TooltipTrigger
                          type="button"
                          className="cursor-help rounded-sm text-left underline-offset-4 hover:underline hover:decoration-dotted focus-visible:ring-2 focus-visible:ring-ring">
                          {rules[rule]}
                        </TooltipTrigger>
                        <TooltipContent side="top" className="max-w-64">
                          {description}
                        </TooltipContent>
                      </Tooltip>
                    ) : (
                      <span>{rules[rule]}</span>
                    )}
                    {rule === lockedProtection && (
                      <Tooltip delayDuration={300} disableHoverableContent>
                        <TooltipTrigger
                          type="button"
                          aria-label="Always on"
                          className="ml-auto grid size-6 shrink-0 cursor-help place-items-center rounded-sm text-muted-foreground hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring">
                          <LockKeyhole className="size-3.5" aria-hidden="true" />
                        </TooltipTrigger>
                        <TooltipContent side="top" className="max-w-64">
                          This built-in protection is always on. You can’t disable it or override it for a workload.
                        </TooltipContent>
                      </Tooltip>
                    )}
                    {override && (
                      <StateBadge
                        className="ml-auto min-h-5 px-1.5 font-normal"
                        value={`Override ${override}`}
                        tone="info"
                        title={`Platform ${settings.platform.protections.includes(rule) ? 'On' : 'Off'}`}
                      />
                    )}
                  </li>
                );
              })}
            </ul>
          </section>
        );
      })}
      {!!visibleLimits.length && (
        <section className="py-2.5" aria-label="Resource limits">
          <h3 className={groupHeadingClassName}>Resource limits</h3>
          <ul>
            {visibleLimits.map(({ metric, label, Icon, maximum }) => (
              <li key={metric} className={cardRowClassName}>
                <Icon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
                {label}
                {overrides?.[metric] && (
                  <StateBadge
                    value="Override"
                    tone="info"
                    className="min-h-5 px-1.5 font-normal"
                    title={`Platform ${ceilingText(settings.platform, metric)}`}
                  />
                )}
                <span className="ml-auto text-right text-xs tabular-nums">
                  {ceilingText(policy, metric)}
                  {policy.restrictLimits && maximum ? ' per container' : ''}
                </span>
              </li>
            ))}
          </ul>
        </section>
      )}
    </>
  );
}

const cardRowClassName = 'flex min-h-6 items-center gap-2 py-0.5 text-sm';

export function ResourceLimitWarning({
  policy,
  limits,
}: {
  policy?: PlatformWorkloadPolicy;
  limits: { cpuCores: number; memoryMiB: number };
}) {
  if (!policy?.restrictLimits || policy.mode === 'Disabled') return null;
  const violations: string[] = [];
  for (const [metric, base, scale, unit, value] of [
    ['Cpu', policy.maxNanoCpus, 1e9, 'cores', limits.cpuCores],
    ['Memory', policy.maxMemoryBytes, 1048576, 'MiB', limits.memoryMiB],
  ] as const) {
    if (!base) continue;
    const maximum = base / scale;
    if (!(value > 0 && value <= maximum))
      violations.push(metric + ' limit: choose a finite value of ' + maximum + ' ' + unit + ' or less.');
  }
  if (!violations.length) return null;
  return (
    <AlertMessage type="warning" title="Resource limits">
      {violations.map((reason) => (
        <p key={reason}>{reason}</p>
      ))}
    </AlertMessage>
  );
}

const modeAppearance: Record<PlatformPolicyMode, StatusAppearance> = {
  Enforced: {
    Icon: ShieldCheck,
    className: 'text-muted-foreground',
    badgeTone: 'success',
    label: 'Enforced',
  },
  Evaluate: {
    Icon: ShieldHalf,
    className: 'text-muted-foreground',
    badgeTone: 'warning',
    label: 'Evaluate',
  },
  Disabled: { Icon: ShieldOff, className: 'text-muted-foreground', badgeTone: 'neutral', label: 'Disabled' },
};

/** Platform protections that apply to a saved workload, shown with its other tab diagnostics. */
export function WorkloadProtectionsIndicator({
  platformId,
  kind,
  resourceId,
}: {
  platformId?: string | null;
  kind: WorkloadKind;
  resourceId: string;
}) {
  const { policy, settings, isLoading, error } = useWorkloadProtections(platformId, kind, resourceId);
  const platforms = useContext(PlatformInventoryContext)?.platforms;
  if (!platformId || isLoading || policy?.mode === PlatformPolicyMode.Disabled) return null;
  const appearance = policy
    ? modeAppearance[policy.mode]
    : { Icon: Shield, className: 'text-muted-foreground', label: isLoading ? 'Loading' : 'Unavailable' };
  return (
    <StatusPopover
      title="Platform protections"
      ariaLabel={`Platform protections: ${appearance.label}`}
      appearance={appearance}
      compact={false}
      showLabel={!!policy}>
      {settings && policy ? (
        <div className="-my-1 divide-y">
          <div className="space-y-1 pb-2.5">
            <p className="text-sm font-medium" role="status">
              {protectionCount(policy.protections.length)}
            </p>
            <p className="text-xs leading-relaxed text-muted-foreground">{modeDescription[policy.mode]}</p>
          </div>
          <ProtectionDetails settings={settings} />
          {platforms?.some((platform) => platform.id === platformId) && (
            <div className="pt-2.5">
              <Link
                className="table-link inline-flex items-center gap-1.5 text-xs font-medium text-foreground"
                to={`/platforms/edit/${platformId}#security`}>
                View platform security <ArrowUpRight className="size-3.5" aria-hidden="true" />
              </Link>
            </div>
          )}
        </div>
      ) : (
        <p className="text-sm text-muted-foreground">
          {isLoading
            ? 'Loading Platform protections…'
            : error
              ? requestErrorMessage(error)
              : 'Platform protections are unavailable.'}
        </p>
      )}
    </StatusPopover>
  );
}

const protectionCount = (count: number) =>
  count ? `${count} ${count === 1 ? 'protection' : 'protections'} enabled` : 'No protections enabled';

const groupHeadingClassName = 'mb-1.5 flex items-center justify-between text-xs font-semibold text-foreground';
const ruleListClassName = 'divide-y overflow-hidden rounded-md border';
const ruleRowClassName = 'px-3 py-2';
const limitInputClassName = 'text-xs text-muted-foreground [&_input]:text-foreground';

function Protections({
  platformId,
  settings,
  swarm,
  capacity,
}: {
  platformId: string;
  settings: PlatformSecurityView;
  swarm: boolean;
  capacity?: { cpuCores?: number; memoryBytes?: number };
}) {
  const client = useQueryClient();
  const [draft, setDraft] = useState<{ policy: PlatformWorkloadPolicy; revision: number }>();
  const { mutate, error, isPending } = useMutate('replacePlatformPolicy', {
    onSuccess: (response) => {
      const security = ['getPlatformSecurity', { id: platformId }];
      const workloads = { queryKey: ['getWorkloadProtections', { id: platformId }] };
      // An initial read without cached data survives invalidation unless cancelled first.
      void client.cancelQueries({ queryKey: security, exact: true });
      void client.cancelQueries(workloads);
      client.setQueryData(security, response);
      void client.invalidateQueries(workloads);
      setDraft(undefined);
    },
  });
  const policy = draft?.policy ?? settings.policy;
  const change = (patch: Partial<PlatformWorkloadPolicy>) => {
    const next = { ...policy, ...patch };
    const revision = draft?.revision ?? settings.revision;
    setDraft(
      revision === settings.revision && samePolicy(next, settings.policy) ? undefined : { policy: next, revision },
    );
  };
  const strict = configurableRules.filter((rule) => !swarm || rule !== PlatformProtection.NoNewPrivileges);
  const standard = strict.filter(
    (rule) => rule !== PlatformProtection.NonRoot && rule !== PlatformProtection.ReadOnlyRoot,
  );
  const matches = (rules: PlatformProtection[]) =>
    configurableRules.every((rule) => policy.protections.includes(rule) === rules.includes(rule));
  const baseline = matches(standard) ? 'standard' : matches(strict) ? 'strict' : '';
  const selectedMode = modeOptions.find((option) => option.value === policy.mode);
  const locked = !settings.canManage || isPending;
  const limitErrors: Partial<ReturnType<typeof limitCeilingErrors>> = policy.restrictLimits
    ? limitCeilingErrors(policy, settings.policy, capacity)
    : {};
  const invalid = Object.values(limitErrors).some(Boolean);
  return (
    <DetailSection
      title="Workload protections"
      icon={ShieldCheck}
      actions={draft && <StateBadge value="Unsaved changes" tone="info" />}
      footer={
        settings.canManage && (
          <div className="flex flex-wrap items-center justify-between gap-3">
            <p className="text-xs text-muted-foreground">Changes apply to subsequent workload operations.</p>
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
                disabled={!draft || isPending || invalid || draft.revision !== settings.revision}
                onClick={() => draft && mutate({ id: platformId, data: draft })}>
                Save protections
              </Button>
            </div>
          </div>
        )
      }>
      <div className="@container min-w-0 space-y-4">
        {settings.canManage ? (
          <div className="grid gap-4 @min-[30rem]:grid-cols-2">
            <div className="space-y-1.5">
              <span aria-hidden className="block min-h-5 text-sm font-medium">
                Policy mode
              </span>
              <DescribedSelect
                value={policy.mode}
                onValueChange={(mode) => change({ mode })}
                options={modeOptions}
                disabled={locked}
                aria-label="Policy mode"
                aria-describedby="platform-security-mode-description"
                className="w-full shadow-none"
                contentClassName="w-96"
                align="start"
              />

              <p id="platform-security-mode-description" className="text-xs leading-relaxed text-muted-foreground">
                {selectedMode?.description ?? modeDescription[policy.mode]}
              </p>
            </div>
            <div className="space-y-1.5">
              <div className="flex min-h-5 items-center gap-2">
                <span id="security-baseline-label" className="text-sm font-medium">
                  Baseline
                </span>
                {!baseline && <StateBadge value="Custom" tone="neutral" className="min-h-5 font-normal" />}
              </div>
              <SegmentedControl
                aria-labelledby="security-baseline-label"
                options={baselines}
                value={baseline}
                disabled={locked}
                size="form"
                className="w-full *:flex-1"
                onValueChange={(value) =>
                  change({ protections: [lockedProtection, ...(value === 'strict' ? strict : standard)] })
                }
              />

              <p className="text-xs leading-relaxed text-muted-foreground">
                {baseline === 'strict'
                  ? 'The Strict baseline also requires a non-root user and a read-only root filesystem.'
                  : baseline === 'standard'
                    ? 'Default rules for host access and container privileges.'
                    : 'Selecting a baseline replaces your custom rule selection.'}
              </p>
            </div>
          </div>
        ) : (
          <div className="space-y-2">
            <dl className="flex flex-wrap gap-x-6 gap-y-2 text-sm">
              <div className="flex items-center gap-2">
                <dt className="text-muted-foreground">Policy mode</dt>
                <dd>
                  <StateBadge value={policy.mode} tone={modeAppearance[policy.mode].badgeTone} />
                </dd>
              </div>
              <div className="flex items-center gap-2">
                <dt className="text-muted-foreground">Baseline</dt>
                <dd className="font-medium">{baselines.find(({ value }) => value === baseline)?.label ?? 'Custom'}</dd>
              </div>
            </dl>
            <p className="text-xs text-muted-foreground">{selectedMode?.description ?? modeDescription[policy.mode]}</p>
          </div>
        )}
        <div className="space-y-2">
          {protectionGroups.map((group) => (
            <ProtectionGroup
              key={group.title}
              title={group.title}
              enabled={
                group.rules.filter((rule) => rule === lockedProtection || policy.protections.includes(rule)).length
              }
              total={group.rules.length}
              inactive={policy.mode === PlatformPolicyMode.Disabled}
              disabled={locked}>
              {group.rules.map((rule) => (
                <SecurityRuleRow
                  key={rule}
                  label={rules[rule]}
                  readOnly={!settings.canManage || rule === lockedProtection}
                  description={ruleDescriptions[rule]}
                  className={cn(ruleRowClassName, rule === lockedProtection && 'bg-muted/40')}>
                  {(id, descriptionId) =>
                    rule === lockedProtection ? (
                      <StateBadge value="Always on" tone="neutral" className="shrink-0 font-normal" />
                    ) : !settings.canManage ? (
                      <span className="text-xs font-medium">{policy.protections.includes(rule) ? 'On' : 'Off'}</span>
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
            </ProtectionGroup>
          ))}
          {swarm &&
            policy.mode === PlatformPolicyMode.Enforced &&
            policy.protections.includes(PlatformProtection.NoNewPrivileges) && (
              <AlertMessage type="warning" title="Swarm Stack support">
                Requiring no-new-privileges in Enforced mode blocks Swarm Stack applies. Docker stack deploy cannot
                apply this setting.
              </AlertMessage>
            )}
          <fieldset disabled={locked} className="min-w-0">
            <legend className="sr-only">Resource governance</legend>
            <div className={ruleListClassName}>
              <SecurityRuleRow
                label="Restrict resource limits"
                readOnly={!settings.canManage}
                description={
                  !settings.canManage && policy.restrictLimits
                    ? `Per container · CPU ${ceilingText(policy, 'cpu')} · Memory ${ceilingText(policy, 'memory')}`
                    : 'Per-container CPU and memory ceilings. Workloads inherit these ceilings by default.'
                }
                className="px-3 py-3">
                {(id, descriptionId) =>
                  !settings.canManage ? (
                    <span className="text-xs font-medium">{policy.restrictLimits ? 'On' : 'Off'}</span>
                  ) : (
                    <Switch
                      id={id}
                      aria-describedby={descriptionId}
                      className="shrink-0"
                      checked={policy.restrictLimits}
                      onCheckedChange={(restrictLimits) => change({ restrictLimits })}
                    />
                  )
                }
              </SecurityRuleRow>
              {settings.canManage && policy.restrictLimits && (
                <div className="grid gap-3 border-t bg-muted/20 px-3 py-3 sm:grid-cols-2">
                  <ResourceLimitInput
                    metric="Cpu"
                    className={limitInputClassName}
                    max={capacity?.cpuCores}
                    error={limitErrors.cpu}
                    value={policy.maxNanoCpus}
                    onChange={(maxNanoCpus) => change({ maxNanoCpus })}
                  />
                  <ResourceLimitInput
                    metric="Memory"
                    className={limitInputClassName}
                    max={capacity?.memoryBytes ? Math.floor(capacity.memoryBytes / 1048576) : undefined}
                    error={limitErrors.memory}
                    value={policy.maxMemoryBytes}
                    onChange={(maxMemoryBytes) => change({ maxMemoryBytes })}
                  />
                  {limitErrors.missing && (
                    <p className="text-xs text-muted-foreground sm:col-span-2">{limitErrors.missing}</p>
                  )}
                </div>
              )}
            </div>
          </fieldset>
        </div>
      </div>
      {draft && draft.revision !== settings.revision && (
        <AlertMessage type="warning" title="The Platform policy changed">
          Discard your draft to review the latest settings.
        </AlertMessage>
      )}
      {error && (
        <AlertMessage type="error" title="Could not save protections">
          {requestErrorMessage(error)}
        </AlertMessage>
      )}
    </DetailSection>
  );
}

const samePolicy = (a: PlatformWorkloadPolicy, b: PlatformWorkloadPolicy) =>
  a.mode === b.mode &&
  a.restrictLimits === b.restrictLimits &&
  (a.maxNanoCpus ?? null) === (b.maxNanoCpus ?? null) &&
  (a.maxMemoryBytes ?? null) === (b.maxMemoryBytes ?? null) &&
  a.protections.length === b.protections.length &&
  a.protections.every((rule) => b.protections.includes(rule));

function ProtectionGroup({
  title,
  enabled,
  total,
  inactive,
  disabled,
  children,
}: {
  title: string;
  enabled: number;
  total: number;
  inactive: boolean;
  disabled: boolean;
  children: ReactNode;
}) {
  const titleId = useId();
  const Icon = title === 'Host access' ? Server : Box;
  return (
    <Collapsible role="group" aria-labelledby={titleId} className={ruleListClassName}>
      <CollapsibleTrigger className="group flex w-full items-center gap-3 px-3 py-3.5 text-left text-sm hover:bg-muted/30 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring data-[state=open]:border-b data-[state=open]:bg-muted/20">
        <Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden />
        <span id={titleId} className="min-w-0 flex-1 font-medium">
          {title}
        </span>{' '}
        <span aria-hidden className="hidden w-20 gap-0.5 @min-[26rem]:flex">
          {Array.from({ length: total }, (_, index) => (
            <span
              key={index}
              className={cn(
                'h-1.5 flex-1 rounded-xs',
                index >= enabled ? 'bg-muted' : inactive ? 'bg-muted-foreground' : 'bg-primary',
              )}
            />
          ))}
        </span>
        <span className="text-xs text-muted-foreground tabular-nums">
          {enabled} of {total} {inactive ? 'selected' : 'on'}
        </span>
        <ChevronDown
          aria-hidden="true"
          className="size-4 shrink-0 text-muted-foreground transition-transform group-data-[state=closed]:-rotate-90 motion-reduce:transition-none"
        />
      </CollapsibleTrigger>
      <CollapsibleContent>
        <fieldset disabled={disabled} className="min-w-0 divide-y">
          {children}
        </fieldset>
      </CollapsibleContent>
    </Collapsible>
  );
}

function PolicyFindings({
  query,
  platform,
  canCheck,
  revision,
  mode,
}: {
  platform: PlatformView;
  canCheck: boolean;
  query: ReturnType<typeof useRead<'getPlatformFindings'>>;
  revision: number;
  mode: PlatformPolicyMode;
}) {
  const formatDateTime = useProfileDateTimeFormatter();
  const findings = query.isError ? undefined : query.data?.data;
  const runtimeIssues =
    findings?.runtime?.items.filter((row) => row.findings.length > 0 || row.state === 'Unverified') ?? [];
  const operations =
    findings?.items.filter(
      (op) => !runtimeIssues.some((row) => row.resourceId === op.resourceId && row.resourceType === op.resourceType),
    ) ?? [];
  const count = operations.length;
  const history = (
    <>
      {findings?.runtime && count > 0 && (
        <p className="border-t pt-3 text-xs text-muted-foreground">
          Last operation check · May include proposed configuration.
        </p>
      )}
      {query.isLoading ? (
        <Loader />
      ) : !findings ? (
        <AlertMessage title="Policy findings unavailable" type="error">
          {query.error && requestErrorMessage(query.error)}
        </AlertMessage>
      ) : count === 0 && findings.runtime ? null : count === 0 ? (
        <div className="flex items-start gap-2.5 rounded-md bg-muted/40 p-3">
          <ClipboardList aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
          <div className="space-y-0.5">
            <p className="text-sm">No recorded findings</p>
            <p className="text-xs text-muted-foreground">
              {findings.unevaluated
                ? incompleteChecks(findings.unevaluated)
                : 'These results come from checks run during operations on workloads you can view.'}
            </p>
          </div>
        </div>
      ) : (
        <ul className="divide-y @min-[54rem]:max-h-96 @min-[54rem]:overflow-y-auto">
          {operations.map((row) => (
            <Collapsible asChild key={row.resourceType + row.resourceId}>
              <li className="space-y-1.5 py-2.5 text-sm first:pt-0 last:pb-0">
                <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                  <TargetCell
                    resourceType={row.resourceType as ActivityResourceType}
                    resourceId={row.resourceId}
                    resourceName={row.name}
                  />
                  <span className="text-xs text-status-warning-foreground">
                    {row.reasons.length} {row.reasons.length === 1 ? 'finding' : 'findings'}
                    {row.reasons.length === 64 && ' shown (reporting limit)'}
                  </span>
                  {(row.mixedRevisions || revision !== row.revision) && (
                    <>
                      <span aria-hidden="true" className="text-xs text-muted-foreground">
                        ·
                      </span>
                      <span className="text-xs text-muted-foreground">
                        {row.mixedRevisions
                          ? 'Some findings come from earlier policy revisions'
                          : `Checked under policy revision ${row.revision}. Current revision is ${revision}.`}
                      </span>
                    </>
                  )}
                  <span className="ml-auto text-xs text-muted-foreground">
                    Latest check{' '}
                    <Timestamp className="text-xs" value={row.evaluatedAt} formatDateTime={formatDateTime} />
                  </span>
                  <CollapsibleTrigger asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-xs"
                      className="group text-muted-foreground"
                      aria-label={`Policy findings for ${row.name}`}>
                      <ChevronDown
                        aria-hidden="true"
                        className="size-4 transition-transform group-data-[state=closed]:-rotate-90 motion-reduce:transition-none"
                      />
                    </Button>
                  </CollapsibleTrigger>
                </div>
                <CollapsibleContent className="space-y-3 pl-5 text-xs leading-relaxed text-muted-foreground">
                  <FindingList reasons={row.reasons} />
                  <OpenWorkload row={row} />
                </CollapsibleContent>
              </li>
            </Collapsible>
          ))}
        </ul>
      )}
      {!!findings?.unevaluated && count > 0 && (
        <p className="text-xs text-muted-foreground">{incompleteChecks(findings.unevaluated)}</p>
      )}
      {findings?.truncated && (
        <p className="text-xs text-muted-foreground">Showing the latest 50 affected workloads.</p>
      )}
    </>
  );
  if (findings?.runtime) {
    return (
      <RuntimeFindings
        runtime={findings.runtime}
        issues={runtimeIssues}
        operations={findings.items}
        revision={revision}
        platformId={platform.id}
        canCheck={canCheck}
        online={platform.status === 'Online'}>
        {history}
      </RuntimeFindings>
    );
  }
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
            {' · Current mode is '}
            {mode}
          </span>
        )
      }>
      {history}
    </DetailSection>
  );
}

function usePlatformFindings(id: string) {
  const security = useRead('getPlatformSecurity', { id });
  const settings = canShowCachedResource(security.error) ? security.data?.data : undefined;
  const enabled = !!settings && settings.policy.mode !== PlatformPolicyMode.Disabled;
  const findings = useRead(
    'getPlatformFindings',
    { id },
    {
      enabled,
      cacheRevision: settings?.revision?.toString(),
    },
  );
  return { security, settings, findings: enabled ? findings : undefined };
}

export function PlatformSecurityCount({ resource }: { resource: PlatformView }) {
  const { findings } = usePlatformFindings(resource.id);
  const count = findings?.isSuccess ? findings.data.data.affected : 0;
  const packages = useHostSecurityCount(resource);
  if (!count && !packages) return null;
  const policyLabel = `${count === 1 ? 'workload' : 'workloads'} with recorded policy findings`;
  const packageLabel = `pending host security ${packages === 1 ? 'update' : 'updates'}`;
  return (
    <span className="inline-flex items-center gap-1 tabular-nums">
      {count > 0 && (
        <Tooltip>
          <TooltipTrigger asChild>
            <Badge variant="secondary">
              {count}
              <span className="sr-only"> {policyLabel}</span>
            </Badge>
          </TooltipTrigger>
          <TooltipContent>
            {count} {policyLabel}
          </TooltipContent>
        </Tooltip>
      )}
      {packages > 0 && (
        <Tooltip>
          <TooltipTrigger asChild>
            <Badge variant="outline" className={statusBadgeClass.warning}>
              <Package aria-hidden />
              {packages}
              <span className="sr-only"> {packageLabel}</span>
            </Badge>
          </TooltipTrigger>
          <TooltipContent>
            {packages} {packageLabel}
          </TooltipContent>
        </Tooltip>
      )}
    </span>
  );
}

const supportTone = (value?: boolean | null) =>
  value == null ? 'text-muted-foreground' : value ? 'text-status-success-foreground' : 'text-status-warning-foreground';
const supportLabel = (value?: boolean | null) => (value == null ? 'Unknown' : value ? 'Supported' : 'Unsupported');

export function PlatformSecurityTab({ platform }: { platform: PlatformView }) {
  const { security: query, settings, findings } = usePlatformFindings(platform.id);
  const canCheck = settings?.canManage === true && !isPlatformPaused(platform.status);
  const hostUpdates = useHostUpdates(platform);
  const descriptor = platform.platformDescriptor;
  const info = descriptor?.$type === 'Docker' || descriptor?.$type === 'DockerSwarm' ? descriptor.security : undefined;
  const securityOptions = info?.securityOptions;
  const reportedOption = (name: string) =>
    securityOptions == null ? 'Unknown' : dockerSecurityOption(securityOptions, name) ? 'Reported' : 'Not reported';
  const swarm = descriptor?.$type === 'DockerSwarm';
  const capacity = swarm
    ? undefined
    : { cpuCores: platform.cpuCount ?? undefined, memoryBytes: platform.memTotal ?? undefined };
  return (
    <div className="@container">
      <div className="grid grid-cols-1 items-start gap-(--section-gap) @min-[54rem]:grid-rows-[auto_1fr] @min-[54rem]:grid-cols-[minmax(0,3fr)_minmax(0,2fr)]">
        {findings && settings && (
          <PolicyFindings
            platform={platform}
            canCheck={canCheck}
            query={findings}
            revision={settings.revision}
            mode={settings.policy.mode}
          />
        )}
        <HostUpdatesSection key={platform.id} platform={platform} canCheck={canCheck} updates={hostUpdates} />
        <div
          className={cn(
            'min-w-0 space-y-(--section-gap)',
            !findings && '@min-[54rem]:col-start-1 @min-[54rem]:row-span-2 @min-[54rem]:row-start-1',
          )}>
          {query.isLoading ? (
            <Loader />
          ) : settings ? (
            <Fragment key={platform.id}>
              <Protections
                key={String(settings.canManage)}
                platformId={platform.id}
                settings={settings}
                swarm={swarm}
                capacity={capacity}
              />
              {settings.canManage && (
                <WorkloadOverridesSection capacity={capacity} platformId={platform.id} swarm={swarm} />
              )}
            </Fragment>
          ) : (
            <AlertMessage title="Platform protections unavailable" type="error">
              {query.error && requestErrorMessage(query.error)}
            </AlertMessage>
          )}
        </div>
        <div className="min-w-0 space-y-(--section-gap)">
          <PlatformTransport platform={platform} />
          <DetailSection
            title="Host & daemon"
            icon={Server}
            footer={
              <a
                className="table-link inline-flex items-center gap-1 text-xs font-medium text-foreground"
                href={hostUpdates.guideUrl}
                target="_blank"
                rel="noreferrer">
                <BookOpen className="size-3.5" aria-hidden="true" /> Platform security guide
              </a>
            }>
            <dl className="divide-y text-sm">
              {Object.entries({
                ...(platform.connectorType === PlatformConnectorType.Local && { Connection: 'Unix socket' }),
                'Rootless daemon': reportedOption('rootless'),
                'User namespaces': reportedOption('userns'),
                'Engine version': platform.serverVersion,
                'Kernel version': info?.kernelVersion,
                Cgroups: [info?.cgroupVersion, info?.cgroupDriver].filter(Boolean).join(' · ') || 'Unknown',
                'CPU quota': <span className={supportTone(info?.cpuCfsQuota)}>{supportLabel(info?.cpuCfsQuota)}</span>,
                'Memory limit': (
                  <span className={supportTone(info?.memoryLimit)}>{supportLabel(info?.memoryLimit)}</span>
                ),
                'Security options': info?.securityOptions?.join(', ') ?? 'Unknown',
                'Authorization plugins': info?.authorizationPlugins?.join(', ') ?? 'Unknown',
              }).map(([label, value]) => (
                <div
                  key={label}
                  className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 py-1.5 first:pt-0 last:pb-0">
                  <dt className="text-muted-foreground">{label}</dt>
                  <dd className="ml-auto min-w-0 text-end wrap-anywhere">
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
