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
| Scheduled action | Evaluate the resource schedule and run-as identity. Backup schedules, Script schedules and application updates have different [entitlements](authorization-and-licensing.md). |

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
rechecks Automated Operations for schedules, webhooks and automatic placement.
Cancelling a run cannot undo calls it already made.

Check [schedule dispatch](../../src/server/src/workers/schedules/tests.rs)
and [Script execution](../../src/infrastructure/adapters/tests/script_execution.rs)
when changing trigger handling.
