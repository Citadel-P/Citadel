# Make Workflow and Script schedules available in Community

Related to #62 · Follows [ADR 0011 on Community backup schedules](https://github.com/Citadel-P/Citadel/blob/main/docs/decisions/0011-community-capabilities.md)

## Why

Community users can build a workflow that stops a development Stack, runs a backup and starts the Stack again. Today they must start that workflow manually or use an external scheduler. They can already schedule the backup itself.

Let users schedule the whole sequence in Citadel. Apply the same rule to standalone Scripts so users can schedule a maintenance task without wrapping it in a one-step workflow.

## Decision

Make time-based schedules for Workflows and Scripts available in Community. Keep the existing cron syntax, time zone support and scheduling safeguards. Introduce no edition-specific limits on schedule count or frequency.

**A schedule determines when a run starts.** The user's permissions and the capabilities required by each action, execution identity and executor still determine what can run.

| Capability | Community | Team |
|---|---|---|
| Manual and scheduled Workflows | Yes | Yes |
| Manual and scheduled Scripts on Core or a specific Agent | Yes | Yes |
| Scheduled backups run by an authorized User | Yes | Yes |
| Script event triggers for Workflows | No | Yes |
| Webhook-triggered execution | No | Yes |
| Automatic Agent selection for Scripts | No | Yes |
| Service Account execution where supported | No | Yes |
| Scheduled Citadel application updates | No | Yes |

Keep the visual designer, YAML editor, parallel execution, run history and logs available in Community. Preserve existing licensing for automatic workload updates, Build Pools and other individually gated operations.

## Expected experience

- **Workflows → Config → Triggers** lets a Community user choose Schedule, enter a cron expression and time zone, save it and disable it later. The Team indicator belongs on the Script event option.
- **Scripts → Config → Schedule** offers the same scheduling access. Webhooks and automatic Agent selection retain their own Team indicators.
- **Instance schedules** shows eligible Community schedules and their next occurrence. If a run is blocked, identify the specific permission or capability required.
- **After a downgrade**, eligible User schedules continue without editing or resaving them. Keep paid configurations intact. Never silently change the run-as identity, choose another executor or omit a required step.

## Implementation checklist

- [ ] Separate time-based scheduling from the `AutomatedOperations` checks for Workflow and Script configuration, scheduler selection, enqueueing and dispatch.
- [ ] Preserve independent checks for event and webhook triggers, execution identity, executor placement and each workflow action. Apply the same rules through the UI, YAML and API.
- [ ] Update both forms, schedule listings, license impact previews and blocked-run messages.
- [ ] Preserve time zone handling, overlap prevention, missed-occurrence behavior and existing recovery rules.
- [ ] Update the Community commitment, licensing matrix, resource guides and authorization specification. Record the change in a follow-up decision linked to ADR 0011.

## Acceptance tests

| Scenario | Expected result |
|---|---|
| Community user schedules a Workflow with eligible actions | The saved workflow starts at the configured time with the browser closed. Runs shows the scheduled trigger and result. |
| Community user schedules a Script on Core and then on a specific Agent | Both placements work with the authorized User identity and saved arguments. |
| User disables or edits a schedule | The old occurrence cannot start a run. Re-enabling uses the updated schedule. |
| Community user submits a Team-only trigger or executor through the API or YAML | The server enforces the applicable capability even if the UI is bypassed. |
| A scheduled Workflow includes a paid action | Scheduling grants no additional entitlement. A blocked action cannot be reported as successful. |
| Permissions are revoked before dispatch | Execution respects current permissions and records an actionable reason. |
| Team expires with eligible and paid schedules configured | Eligible schedules continue. Paid execution remains blocked without identity or executor fallback. Restoring Team requires no configuration rewrite. |
| Core restarts or an earlier run is still active | Existing scheduling and concurrency rules prevent duplicate execution. |
| Existing backup schedules and scheduled Citadel updates | User backup schedules remain free. Scheduled application updates retain their existing gate. |

## Follow-up proposals for #62

These are roadmap candidates. This issue can close when the scheduling change and regression tests are complete.

| Priority | Proposal | User benefit |
|---|---|---|
| 1 | Make Run Backup, Deploy Stack and Wait for Health independently configurable | Combine them with other resources while preserving the protected deployment sequence. |
| 2 | Add output-based conditions to **Run when** in Community | Branch on typed results without writing a Script. |
| 3 | Add HTTP Check and HTTP Request | Verify application readiness and integrate external services. |
| 4 | Add rollback and explore Team approvals and maintenance windows | Control production changes and recovery. |
| 5 | Explore Team triggers for Git pushes, webhooks, build completion, available updates, unhealthy workloads, alerts and backup failures | Respond to events without repeated polling. Define deduplication and loop prevention before enabling automatic recovery. |
| 6 | Add temporary containers, scaling, reusable workflows and starter templates | Support migrations, maintenance and repeatable delivery. Track image scanning separately under #203. |

Prefer an **Update available** trigger that reuses Citadel's existing detection over a standalone **Check for updates** step until a concrete workflow needs an on-demand check. Keep final notifications in workflow alert rules. Use step settings for timeouts and safe retries, and graph connections for parallel execution.
