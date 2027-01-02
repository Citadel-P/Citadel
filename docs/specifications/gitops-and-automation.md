# GitOps and automation

A Git Repository can feed many Stacks and Builds. Synchronizing that
repository advances the available source. Each consumer independently
decides whether a change is relevant and whether it can execute.

## Distinguish the trigger from the revision

| Trigger | Selection and limits |
| --- | --- |
| Git Stack check | Compare the branch with the applied commit or reviewed import revision and relevant paths. A later branch-tracking apply can resolve a newer commit. Advance the comparison only after a successful full Apply. |
| Git Stack webhook | An imported Stack first requires a full Apply. Require an enabled webhook, unpinned Git source, whole-Stack auto-deploy policy and no host commands. A delivery SHA alone does not pin the apply. |
| Git Stack image update | Inspect eligible tagged images using Compose inputs from the applied commit or matching import revision. An automatic image-only update retains that revision. Digest pins and Build-supplied images have separate ownership. |
| Build webhook | Check repository, branch and changed paths against context and Dockerfile. The [Build](builds-and-build-pools.md) records its own resolved commit. |
| Scheduled action | Evaluate the resource schedule, run-as identity and [execution entitlements](authorization-and-licensing.md). |

[Webhook authentication](../content/docs/guides/webhooks.md) alone cannot
authorize a mutation. Community supports Git synchronization and pending
change detection. Stack webhooks check Automated Operations at enqueue and
again at dispatch. The worker discards queued deliveries if the capability
is disabled. [Automatic deployment from Git or image checks](../../src/features/stacks/src/service/update_checks.rs)
requires both Automated Operations and Operational Guardrails.
For Git Stacks, a commit can change dependencies, environment and networks
together, so automatic deployment of a Git change targets the whole Stack. A
[Build publication](builds-and-build-pools.md#consumer-and-failure-boundaries)
can instead target individual services on Standalone.

## Delivery, retries and rollback

[Stack webhook processing](../../src/features/stacks/src/webhooks.rs)
distinguishes confirmed path matches from incomplete diffs. A delayed delivery
matching the successful full apply and configuration can be skipped. For a
delivery without a commit, coalesce equivalent pending branch checks. When
that check resolves a head for dispatch, apply that exact revision. Otherwise
an unpinned apply can resolve a newer branch head. Keep
the retry budget and delay when an equivalent delivery arrives during backoff.
A confirmed failure can be retried under the [bounded queue rules](../content/docs/resources/stacks/git.md#branch-checks-and-retries).
An uncertain execution outcome requires [reconciliation](durable-operations.md).

A successful full apply advancing the commit preserves the previous healthy
release. Applying one service does not advance the Stack's recorded revision.
[Rollback](../content/docs/resources/stacks/git.md#rollback) restores the
selected configuration and pins its recorded commit. A missing revision blocks
rollback. Never substitute the current branch head. Review settings before
unpinning. Secrets resolve again and stored application data is unchanged by
the choice of Git revision alone.

## Runtime drift

Compare a Standalone Stack to its deployed baseline. For Git, use the deployed
commit as the baseline even when the branch advances. Respect intentional
stops. Swarm handles Task convergence separately.
[Drift tests](../../src/features/stacks/src/service/tests.rs)
cover multi-file inputs and missing baselines. [Webhook persistence tests](../../src/infrastructure/adapters/tests/stack_webhooks.rs)
cover atomic queueing and settlement with apply.

## Scheduled work and Scripts

The [scheduler](../../src/server/src/workers/schedules/handlers.rs) hands due
work to each resource's handler. A calendar time establishes eligibility.
Admission, target availability and an active attempt can delay or prevent
execution. Check the resource run or Activity for the outcome. A successful
scheduler check alone does not establish that the job ran.

For [Scripts](../content/docs/resources/scripts.md), separate the triggering
actor, the saved run-as identity and the execution host. A Test can execute
unsaved code with the saved identity even while the Script is disabled.
It requires authority to use that identity and can cause real changes.
Manual, scheduled and webhook runs use saved code. The [execution service](../../src/features/scripts/src/service/execution.rs)
rechecks Automated Operations for webhooks and automatic placement.
Scheduled admission checks placement and identity on the locked Script row.
License changes trigger rediscovery of blocked schedules. The token issuer
rechecks the identity and Service Account entitlement before execution.
Cancelling a run cannot undo calls it already made.

The [Script contract](../../src/features/scripts/src/contract.rs) declares
bounded public inputs and outputs. Scripts and workflows share the same
[public parameter types and validation](../../src/features/primitives/src/parameters.rs)
for text, numbers, booleans and lists of text. A typed input overrides its default by
name. Admission validates the merged object while holding the Script lock.
The run dialog prefills values from the Script detail or current draft. The
table uses default names from the summary without fetching the Script. Reset
removes the per-run override. Draft tests merge overrides with edited defaults.
Scripts without declared inputs retain their original argument behavior.
Scheduled executions require complete defaults.

Script writes accept input definitions only. Core [parses TypeScript](../../src/features/scripts/src/outputs.rs)
with Tree-sitter on preview, save and draft admission. The authenticated preview
uses Script Write permission and causes no mutation or invalidation. Preview
returns partial references and a diagnostic on invalid output calls. Save and
draft admission still reject invalid output definitions. Preview and Script
detail include up to 512 source locations for public literal input names and
output calls in source order using one-based UTF-16 columns. These are transient
editor hints, omitted from Script lists and persisted contracts. The optional
`inferredInputs` map reports consistent hints from annotations, strict
comparisons, `typeof` and `Array.isArray`. A syntax error, analysis limit or
reference cap marks a preview as truncated. The form keeps the last input
declarations until it receives a complete preview. A complete preview that
loses its previous type hint asks for a type if there is no default or
manual choice.
The visual form seeds each new input from a source hint or, if absent, a
valid JSON default. Editing a default never changes a declared type. An
incomplete numeric default blocks saving. Ambiguous inputs require a type
choice. Manual changes take precedence. A saved input follows source edits
only when complete analysis infers its declared type. The form removes
orphaned detected inputs and their defaults together. Removed settings stay
in memory for undo during the edit session and are excluded from the saved
draft. Unreferenced manual declarations remain available for dynamic access.
Deleting a declaration removes its default unless a remaining row uses the
same name. Switching to free-form JSON preserves defaults. An empty editor
suppresses output removal warnings. Existing untyped Scripts require an
explicit choice to enable typed inputs. Monaco uses the active form's input types for TypeScript
diagnostics and completions, retaining JSON types for undeclared fields.
The editor disposes the input declarations on unmount. HTTP and realtime
detail views reuse up to 32 successful analyses keyed by code hash and contract.
The cache holds neither source nor defaults. Preview, save and draft admission
still parse independently.
Core accepts only submitted declarations and never derives
run requirements from preview metadata. The Script catalog and realtime updates
carry saved types, defaulted names and creation time. The table defaults to
newest first. The workflow inspector offers a link to configure missing inputs
to users with Write access. The editor changes the same FormBuilder
inputs and JSON defaults as manual configuration. The parser
recognizes direct calls with literal names, common expressions, scoped variables
and explicit types. Ambiguous values, including calls to shadowed conversions
and library functions such as `JSON.stringify`, require annotations. Code is never run
during detection. A save replaces the output map, including removals. Previously
saved Scripts retain their stored contract until saved again. Draft tests derive
outputs from the exact code queued under the existing version check. Conditional
outputs may be absent. A binding to an absent value blocks the receiving step.
Core validates each emitted value against the queued snapshot before settlement.
Only a confirmed successful
attempt persists outputs. No output is extracted from logs. See
[workflow input resolution](durable-operations.md) for cross-step behavior.

Check [schedule dispatch](../../src/server/src/workers/schedules/tests.rs)
and [Script execution](../../src/infrastructure/adapters/tests/script_execution.rs)
when changing trigger handling.

## Workflow Git synchronization

`gitSync` targets the saved default branch once per repository per run.
Preparation requires Execute. The [queue transaction](../../src/infrastructure/adapters/src/persistence/postgres/git/repositories/execution/queries.rs)
checks the current grant, repository version, idle state and active workflow
step before linking the claim and queuing the ref. It uses the automated
sync path so a workflow cannot retry an interrupted hook that needs manual review.

The worker settles the claim under the native attempt timestamp fence
before requeuing any later requests. It records the branch, source association
version, commit and whether the previous successful SHA differed. The first
successful sync counts as changed. Cancellation waits for admitted work.
Stale attempts without hooks follow normal Git recovery. Interrupted hooks
leave the outcome unconfirmed. The [workflow persistence regression](../../src/infrastructure/adapters/tests/stack_persistence/workflows.rs)
checks admission and the [Build handoff](builds-and-build-pools.md#workflow-builds).

## Workflow triggers

New workflows and renames follow Deployment naming rules (1–64 ASCII
letters, digits, dots, hyphens or underscores, starting with a letter or digit).
Unchanged saved names remain valid for execution. Empty new workflows cannot
be saved and the designer waits for interaction before showing step errors.

A saved personal workflow allows manual runs and at most one optional
automatic trigger. Schedules are available in Community. Script events
require Automated Operations when enabled, when admitting a run and
before dispatching steps. Execution uses the
definition owner's current identity and resource grants. Pausing an
automatic trigger preserves the configuration and leaves manual runs
available. Execution changes, pausing and deletion drop pending occurrences.
Name, description, tag and canvas position edits preserve the pending request
and schedule watermark. A stale refusal can discard only its claimed revision.
Accepted runs retain their own snapshots.

- **Schedule** uses the resource scheduler and the shared five-field cron
  parser with an IANA time zone. Changing execution settings sets the schedule watermark to
  at least the current minute. Only a matching UTC minute after that
  watermark is eligible. A repeated local time can match twice across
  daylight saving changes. Core skips missed minutes after downtime.
  Personal definitions stay out of the installation-wide schedule catalog.
- **Script event** requires Execute on an enabled source Script. A change
  from Queued or Running to the selected Succeeded or Failed status
  enqueues the occurrence in the Script settlement transaction. This
  includes Test, manual, scheduled and webhook runs regardless of who
  started them. Unconfirmed attempts and workflow children never trigger workflows. The
  source Script must remain accessible and enabled for automatic dispatch.

The [trigger repository](../../src/infrastructure/adapters/src/persistence/postgres/workflows/triggers.rs)
keeps at most one pending occurrence per definition. Concurrent events
coalesce. An already active workflow skips new occurrences. The workflow
worker wakes on commit and checks both pending requests and run deadlines
after restart or a missed wakeup. Claiming a pending request atomically
moves its next eligible time forward by five seconds. A transient failure
therefore leaves the same key available for retry while other requests
can proceed. A timer that waits for a definition lock across a minute
boundary expires without advancing the watermark.

Core checks the saved revision, permissions and native target preconditions before
consuming the request key in the run insert transaction. A refused start,
including a busy target at admission, creates no run. A committed request
survives a restart without creating a second run.

### Blocked automatic starts

If Core permanently refuses a queued request, it records a timestamp and
one safe reason category while consuming the matching request and revision
in the same transaction. The workflow list shows **Automatic start blocked**
under **Trigger**. Opening it shows the time, a short explanation and a
link to review the workflow. The last run and run history stay unchanged.
The catalog applies the current owner's normal resource visibility checks.
It never includes native error text, Script output or event payloads.

Metadata edits and manual starts preserve the diagnostic. An execution
change, pausing automation or deleting the workflow clears it. Accepting
the next automatic run clears it in the admission transaction, even if a
step later fails. Core invalidates the owner's catalog after commit.
Duplicate requests, skipped occurrences during an active run, ineligible
schedules and transient storage failures do not record a refusal.

[Trigger validation](../../src/features/workflows/src/service/triggers.rs)
covers invalid combinations and schedules. The [PostgreSQL regression](../../src/infrastructure/adapters/tests/stack_persistence/workflows.rs)
covers actor filtering, private schedule projections, event matching,
schedule races, retry fairness, edits, duplicate suppression and atomic admission.
