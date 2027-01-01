import { useState } from 'react';
import { Link } from 'react-router';
import { ChevronDown, ArrowUpRight } from 'lucide-react';
import {
  AlertResourceType,
  AlertRuleStatus,
  AlertType,
  LicenseCapability,
  type StartWorkflowInput,
  type WorkflowRunView,
} from '@/api/generated/api.types';
import { SelectField } from '@/components/custom/common';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { Collapsible, CollapsibleTrigger, CollapsibleContent } from '@/components/ui/collapsible';
import { Button } from '@/components/ui/button';
import { useOpenAlertEventSheet } from '@/features/alerters/alert-events/alert-task-sheet';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { useRead } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';

const outcomes = [
  ['successRuleId', 'On success', AlertType.WorkflowSucceeded],
  ['failureRuleId', 'On failure', AlertType.WorkflowFailed],
  ['cancellationRuleId', 'On cancellation', AlertType.WorkflowCancelled],
  ['unconfirmedRuleId', 'On unconfirmed outcome', AlertType.WorkflowUnconfirmed],
] as const;

const clearRules = {
  successRuleId: undefined,
  failureRuleId: undefined,
  cancellationRuleId: undefined,
  unconfirmedRuleId: undefined,
};

export function useWorkflowAlerts(input: StartWorkflowInput, configuring: boolean, yaml = false) {
  const [open, setOpen] = useState(false);
  const count = outcomes.filter(([key]) => input[key]).length;
  const read = useRead('listAlertRules', undefined, {
    enabled: configuring && (yaml || open || count > 0),
    refetchOnWindowFocus: true,
    staleTime: 0,
  });
  const { hasCapability } = useLicenseEntitlements();
  const advanced = hasCapability(LicenseCapability.AdvancedAlerting);
  const catalog = (read.isError ? [] : (read.data?.data.alertRules ?? []))
    .filter(
      (rule) =>
        rule.resourceType === AlertResourceType.Workflow &&
        (rule.isSystem || advanced) &&
        rule.capabilities?.canExecute &&
        rule.status === AlertRuleStatus.Enabled &&
        (!rule.limitedTo.length || rule.limitedTo.some((scope) => scope.resourceType === AlertResourceType.Stack)),
    )
    .map((rule) => ({
      ...rule,
      stackIds: rule.limitedTo
        .filter((scope) => scope.resourceType === AlertResourceType.Stack)
        .map((scope) => scope.resourceId),
    }));
  const rules = catalog.filter((rule) => !rule.stackIds.length || rule.stackIds.some((id) => id === input.stackId));
  const invalid = outcomes.some(
    ([key, , type]) => input[key] && !rules.some((rule) => rule.id === input[key] && rule.type === type),
  );
  const ready = count === 0 || (read.isSuccess && !read.isFetching && !invalid);
  const onOpenChange = (next: boolean) => {
    setOpen(next);
    // Selected rules keep this query active while collapsed. Reopening it
    // would otherwise reuse the old options after another user edited a rule.
    if (next && count > 0) void read.refetch({ cancelRefetch: false });
  };
  return { input, open, onOpenChange, count, read, rules, catalog, ready };
}

export function WorkflowAlerts({
  alerts,
  change,
}: {
  alerts: ReturnType<typeof useWorkflowAlerts>;
  change: (patch: Partial<StartWorkflowInput>) => void;
}) {
  const { input, open, onOpenChange, count, read, rules, ready } = alerts;
  const summary = count ? count + ' selected' : 'Optional';
  return (
    <Collapsible open={open} onOpenChange={onOpenChange} className="@container rounded-md border">
      <CollapsibleTrigger className="group flex w-full items-center gap-2 p-3 text-left hover:bg-muted/50">
        <CitadelIcons.Alert className="size-4 text-muted-foreground" />
        Alerts
        <span className="ml-auto text-xs text-muted-foreground">
          {ready && summary}
          {!ready && read.isFetching && 'Checking rules…'}
          {!ready && !read.isFetching && <span className="text-destructive">Review selections</span>}
        </span>
        <ChevronDown className="size-4 text-muted-foreground group-data-[state=open]:rotate-180" />
      </CollapsibleTrigger>
      <CollapsibleContent className="space-y-3 border-t p-3">
        {read.isError ? (
          <ResourceReadError error={read.error} refetch={read.refetch} isFetching={read.isFetching} />
        ) : read.isPending ? (
          <p role="status">Loading workflow rules…</p>
        ) : (
          <>
            <p className="text-xs text-muted-foreground">
              {!input.stackId
                ? 'Only unscoped Workflow rules are available without a Stack.'
                : rules.length
                  ? 'Each rule controls severity, quiet hours and notification channels.'
                  : 'No enabled workflow rules are available for this Stack. Check your Execute access.'}
            </p>
            <div className="grid gap-3 @sm:grid-cols-2">
              {outcomes.map(([key, label, type]) => {
                const choices = rules.filter((rule) => rule.type === type);
                const selected = choices.find((rule) => rule.id === input[key]);
                const channels = selected?.channels.filter((c) => c.isActive).map((c) => c.name);
                return (
                  <div key={key} className="min-w-0 space-y-1">
                    <span className="text-xs">{label}</span>
                    <SelectField
                      aria-label={label}
                      value={selected?.id ?? (input[key] ? '' : 'All')}
                      allLabel="None"
                      placeholder={input[key] ? 'Unavailable' : 'None'}
                      className="min-w-0"
                      disabled={!choices.length && !input[key]}
                      options={choices.map((rule) => ({ label: rule.name, value: rule.id }))}
                      onChange={(id) => change({ [key]: id === 'All' ? undefined : id })}
                    />
                    {selected && (
                      <p className="break-words text-xs text-muted-foreground">
                        {selected.severity} ·{' '}
                        {channels?.join(', ') ||
                          (selected.channelIds.length ? 'No visible active channels' : 'In-app only')}
                      </p>
                    )}
                    {input[key] && !selected && (
                      <p className="text-xs text-destructive">Rule unavailable. Choose another rule or None.</p>
                    )}
                  </div>
                );
              })}
            </div>
          </>
        )}
        <div className="flex items-center justify-between gap-2">
          <Link
            className="inline-flex items-center gap-1 text-xs text-primary hover:underline"
            to="/alert-rules"
            target="_blank"
            rel="noopener">
            Manage alert rules <ArrowUpRight className="size-3" />
          </Link>
          {count > 0 && (
            <Button variant="ghost" size="sm" type="button" onClick={() => change(clearRules)}>
              Clear selections
            </Button>
          )}
        </div>
      </CollapsibleContent>
    </Collapsible>
  );
}

export function WorkflowAlertResult({ run }: { run: WorkflowRunView }) {
  const open = useOpenAlertEventSheet();
  if (!run.alertStatus) return null;
  const messages: Record<string, string> = {
    Created: run.alertEventId ? 'Alert created' : 'Alert created. The event is no longer available.',
    Pending: 'Evaluating alert rule…',
    Suppressed: 'Alert suppressed by rule settings.',
    SkippedOnUpgrade: 'Notification skipped during upgrade. Choose alert rules for future runs.',
  };
  return (
    <div role="status" className="flex flex-wrap items-center gap-2 rounded-md border p-3">
      <CitadelIcons.Alert className="size-4 text-muted-foreground" />
      {messages[run.alertStatus] ?? 'Alert could not be created. Check the rule and permissions.'}
      {run.alertEventId && (
        <Button type="button" variant="link" size="sm" className="ml-auto" onClick={() => open(run.alertEventId!)}>
          View alert
        </Button>
      )}
    </div>
  );
}
