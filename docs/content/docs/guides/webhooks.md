---
title: "Webhooks"
description: "Configure provider and shared-secret webhooks for supported Citadel resources."
---

Configure each webhook on the resource it triggers. The sender needs access
to the listener URL on your Citadel instance.

For a Git push, choose one of these listeners based on what you want
Citadel to do. The Stack example assumes an unpinned branch and a
change to a watched file.

```mermaid
flowchart LR
    accTitle: Choose a webhook listener for a Git push
    accDescr: A repository listener queues a sync. On an unpinned Git Stack, Notify Only requests a sync and Auto Deploy Stack queues an Apply check. A Build Project listener queues a build.
    Push[Git push] --> Repo[Git<br/>Repository]
    Push --> Stack[Git Stack]
    Push --> Build[Build<br/>Project]
    Repo --> Sync[Sync]
    Stack -->|Notify Only| Sync
    Stack -->|Auto Deploy Stack| Apply[Apply<br/>check]
    Build --> Run[Build<br/>run]
```

A [repository sync](#git-repository-webhooks) can affect several Stacks.
A [Stack webhook](#git-stack-webhooks) follows that Stack's update policy.
A [Build webhook](#build-webhooks) queues a run for one project. The project
controls whether to publish the image. Each linked workload controls
whether to redeploy it automatically.

## Connect an external trigger

1. Open the target Git repository, Stack, Build Project, Script, backup policy or managed Swarm Service.
2. Configure its webhook, choose the provider, and copy its listener URL and authentication settings.
3. Add those settings to the sending service and select only the events you need.
4. Send a test event and check Citadel's Activities or run history.

Confirm the operation's result in Citadel even if the sender reports a successful
delivery. Keep webhook secrets private.

## License Availability

Community supports webhook reception and authentication, Git repository sync,
and detection of pending Git updates.

Team's `Automated Operations` capability is required for a webhook to deploy a
Git Stack, queue a build, run a script, or start a backup. A managed Swarm
Service webhook also requires this capability to check the registry, even for
**Notify only**. To apply a Service update automatically, Citadel also requires
`Operational Guardrails`.

A webhook-triggered build that uses an external Build Pool also requires
`Elastic Build Execution`.

## Listener URL

Webhook URLs use this shape:

```text
https://citadel.example.com/listener/{authType}/{resourceType}/{resourceId}/{execution}
```

Supported URL segments:

| Resource | URL resource type | Execution | Result |
| --- | --- | --- | --- |
| Git repository | `repo` | `pull` | Queue repository sync |
| Git Stack | `stack` | `deploy` | Follow the [Stack update behavior](#git-stack-webhooks). Deployment requires Automated Operations. |
| Build project | `build` | `run` | Queue a build run; execution requires Automated Operations |
| Scripts | `script` | `run` | Queue a script run; execution requires Automated Operations |
| Backup policy | `backup-policy` | `run` | Queue a backup run; execution requires Automated Operations |
| Managed Swarm Service | `swarm-service` | `update` | Check the external image tag with Automated Operations. Automatic Apply also requires Operational Guardrails. |

Supported auth types:

| Provider | `authType` |
| --- | --- |
| GitHub-compatible | `github` |
| GitLab | `gitlab` |
| Generic / CI | `generic` |

Examples:

```text
https://citadel.example.com/listener/github/repo/019f0000-0000-7000-9000-000000000001/pull
https://citadel.example.com/listener/github/stack/019f0000-0000-7000-9000-000000000002/deploy
https://citadel.example.com/listener/github/build/019f0000-0000-7000-9000-000000000003/run
https://citadel.example.com/listener/gitlab/script/019f0000-0000-7000-9000-000000000004/run
https://citadel.example.com/listener/github/backup-policy/019f0000-0000-7000-9000-000000000005/run
https://citadel.example.com/listener/generic/swarm-service/019f0000-0000-7000-9000-000000000006/update
```

The listener is outside `/api/v1` and is intentionally public. Only `/listener/*` needs to be reachable by the external provider.

## Authentication

Webhook authentication is configured on the target resource.

Supported authentication formats:

- GitHub HMAC SHA-256
- GitLab signed webhook
- GitLab legacy token
- Generic shared secret (sent in the `Authorization: Bearer` header)

Every enabled webhook requires a nonempty secret. Citadel validates the provider signature or token before dispatching the webhook.

Citadel encrypts saved webhook secrets with the instance secrets encryption key,
including secrets in retained Stack releases. The API reports `hasSecret` so you
can check whether a secret is configured. Keep the original value with the sender.
If you roll back to an older Stack release, check that its secret still matches the sender.

Unsigned deliveries are rejected for every provider, including previously saved empty-secret configurations. This credential is scoped to the configured webhook and is not a Citadel user access token.

It is also not a Citadel Service Account token. A webhook shared secret only
authenticates delivery to that one listener; it does not receive roles, Team
permissions, or resource access. Use a Service Account token when an external
system needs to call authenticated `/api/v1` endpoints, and never paste that
token into a webhook secret field. Service Account authentication requires
Team's **Custom access control** capability. See
[Service Accounts](/guides/service-accounts).

### Generic / CI

Use Generic / CI when the caller is not sending GitHub or GitLab signatures. Send the configured secret in the HTTP `Authorization` header; never put it in the URL:

```bash
curl -X POST \
  -H "Authorization: Bearer <shared-secret>" \
  -H "Content-Type: application/json" \
  -H "Idempotency-Key: release-123" \
  -d '{"branch":"main","changedPaths":["src/app.cs"]}' \
  "https://citadel.example.com/listener/generic/repo/<resource-id>/pull"
```

The JSON body is optional. Citadel recognizes `branch`, `commitSha` (or `commit`), `repository`, and `changedPaths` when the target action uses Git metadata. When metadata is omitted, Citadel uses the saved resource identity and configured branch. `Idempotency-Key` is recorded for diagnostics; resource processing locks remain the retry-safety boundary.

For Git Stack deployments, supply a full 40- or 64-character hexadecimal commit
ID or omit it to check the branch head. See [Git Stack webhooks](#git-stack-webhooks)
for path filtering and [branch checks and retries](/resources/stacks/git#branch-checks-and-retries)
for delayed deliveries.

### GitHub, Forgejo, And Gitea

Use provider `GitHub` for GitHub webhooks.

Forgejo and Gitea can also use the GitHub-compatible mode when they send an HMAC SHA-256 signature.

Provider setup:

- URL: copy the listener URL from Citadel
- Content type: JSON
- Secret: the Citadel webhook secret
- Event: push

Citadel accepts GitHub `X-Hub-Signature-256` signatures and the compatible `X-Gitea-Signature` and `X-Forgejo-Signature` headers.

### GitLab

Use provider `GitLab` for GitLab webhooks.

GitLab supports two authentication choices in Citadel:

- `GitLab signed webhook`: validates GitLab's signed webhook headers.
- `GitLab token`: validates the legacy `X-Gitlab-Token` header.

Provider setup:

- URL: copy the listener URL from Citadel
- Secret token or signing secret: match the Citadel secret
- Event: push

Use the legacy token mode when you want a simple shared token. Use signed webhook mode when your GitLab version and configuration provide signed webhook headers.

## Branch Filters

Branch filters prevent broad provider events from triggering unrelated work.

If a branch filter is set, Citadel only dispatches push events for that branch. Other branch pushes are accepted as no-op deliveries.

Defaults:

- Git repository webhook: repository default branch
- Git stack webhook: stack webhook branch filter, or the stack branch when the filter is empty
- Build project webhook: build branch
- Script webhook: no default branch unless you configure one
- Backup policy webhook: no default branch unless you configure one

For scripts and backup policies, leave the branch filter empty when a non-Git system is calling the webhook and the payload does not contain a Git branch.

## Git Repository Webhooks

Repository webhooks queue a repository sync.

Use this when a Git provider should notify Citadel after a push instead of waiting for manual sync or polling.

Behavior:

1. Citadel validates the provider, secret, branch, and repository identity when present in the payload.
2. Citadel marks the repository as processing.
3. Citadel queues the normal Git repository sync job with trigger `Webhook`.
4. The repository cache is updated through the same sync path used by manual and scheduled sync.

Repository webhook settings can coexist with manual sync or interval polling.

Common setup:

- Enable Webhook in the Git repository form.
- Select provider and authentication format.
- Generate or enter a secret.
- Save the repository.
- Copy the listener URL into the Git provider.
- Enable the provider's push event.

## Git Stack Webhooks

Open the Git Stack’s **Config → Webhook** section. This example accepts GitHub
pushes to `main`. Save the settings and copy **Listener URL** from your own
instance. The loopback address in the example only works on the same host.

![Enabled Git Stack webhook using GitHub HMAC SHA-256, branch main and a saved secret](../../../public/screenshots/stack-webhook.png)
![Enabled Git Stack webhook using GitHub HMAC SHA-256, branch main and a saved secret](../../../public/screenshots/stack-webhook-dark.png)

Citadel checks the provider, secret, branch and available repository identity.
A Stack pinned to a commit ignores the push. Web Editor Stacks can use a
script webhook for a custom trigger. **Auto Deploy Services** is unavailable
for Git Stacks.

For an unpinned Git Stack, the **Update Behavior** setting controls what
happens next. A matching source means the saved release points to the
configured repository and branch. The first four rows assume the Stack
webhook's API setting `forceDeploy` is off. For path selection, see
[Monorepo](/resources/stacks/git#monorepo).

| Push and source | Disabled | Notify Only | Auto Deploy Stack |
| --- | --- | --- | --- |
| Matching source, at least one watched path changed | Ignore | Queue repository sync | Queue an Apply check |
| Matching source, only unrelated paths | Ignore | Ignore | Ignore |
| Matching source, no paths provided | Ignore | Queue repository sync | Queue a branch check and compare paths when possible |
| Saved source missing or mismatched | Ignore | Queue repository sync | Queue an Apply check without filtering the supplied paths |
| `forceDeploy` enabled, regardless of paths | Ignore | Queue repository sync | Skip path filtering and queue an Apply check |

`forceDeploy` bypasses path filtering only. Citadel still checks the commit
and configuration. **Notify Only** works in Community.
**Auto Deploy Stack** requires `Automated Operations` for webhook deployments.

When paths are missing and `forceDeploy` is off, the worker can skip Apply
if the saved source matches the last successful full Apply and the branch
comparison shows no relevant changes. A queued delivery can also close without
deploying if the same commit and configuration are already applied.
Check **Stack Applied** in Activities to confirm deployment. See
[Git Stack webhook checks and retries](/resources/stacks/git#webhooks).

For Git repository and account setup, see [Git repositories and accounts](/resources/git-repositories).

## Build Webhooks

Build webhooks queue a build project run.

Queueing the run requires `Automated Operations`. If the project uses an
external Build Pool, execution also requires `Elastic Build Execution`.

Use this when a Git provider should build and push an image after a branch update.

Behavior:

1. Citadel validates the provider, secret, branch, and repository identity.
2. Citadel checks that the build project is enabled and has no active run.
3. Citadel checks changed paths against the build context and Dockerfile path.
4. Citadel queues a build run with trigger `Webhook`.
5. The run resolves the configured repository branch to an exact commit, packages the build context, builds on the configured platform, and pushes the configured tags.

Build webhooks use the same one-active-run-per-project rule as manual builds. If a build is already queued, preparing, or running, Citadel rejects the delivery instead of starting a second run.

For monorepos, keep the build context scoped to the service directory. If the provider payload includes changed files, unrelated path changes are accepted as no-op deliveries. If the payload omits changed files, Citadel syncs the repository and diffs the latest successful build commit against the new branch head before deciding.

For build project setup, see [Builds](/resources/builds).

## Script Webhooks

A Script webhook requires `Automated Operations`. After checking authentication
and the optional branch filter, Citadel queues a run with the `Webhook` trigger.
The Script runs as the configured **Run as** User or Service Account.

| Request body | Script arguments |
| --- | --- |
| Empty or whitespace only | `{}` |
| JSON object | The object itself |
| Any other JSON value | The value under `payload`, preserving its JSON type |
| Plain text | The text under `payload`, for example `{"payload":"build complete"}` |

For script setup, see [Scripts](/resources/scripts).

## Backup Policy Webhooks

Backup policy webhooks queue a backup run.

Queueing the backup requires `Automated Operations`.

Use this when another system should trigger backups before a deployment, maintenance window, or external release process.

Behavior:

1. Citadel validates provider authentication and optional branch filter.
2. Citadel checks that the backup policy is enabled.
3. Citadel queues a backup run with trigger `Webhook`.
4. The run uses the policy's configured **Run as** User or Service Account.

Disabled or archived policies do not run from webhooks.

For backup policy setup, see [Backups](/resources/backups).

## Managed Swarm Service Webhooks

Managed Service webhooks trigger the same bounded Registry digest check used by **Check for updates**. They never issue a blind Docker force update.

- The Service must use an external tagged image and have been deployed once so an applied digest exists.
- `Disabled` update behavior makes the delivery a no-op.
- **Notify only** requires `Automated Operations` for a webhook check. It records and streams whether an update is available. Scheduled **Notify only** checks remain available in Community.
- **Auto deploy** requires both `Automated Operations` and `Operational Guardrails` to apply a changed digest.
- Build-backed Services use the Build Project webhook instead; digest-pinned images cannot be checked for a newer tag.

Service webhook deliveries that queue work or need attention create `SwarmServiceWebhookReceived` activities. An up-to-date image does not create an activity. Applying an available image continues through the normal Service operation and reconciliation activities.

## Activities, Runs, And Alerts

Open the target resource's **Activities** for delivery outcomes and its run or
operation history for execution results. A delivery activity can include the
provider, delivery ID, branch, commit, dispatch status, and reason for skipping.

For a Git Stack, open **Stack Webhook Received** and match `deliveryId` to the
provider’s delivery. **Webhook accepted and queued** means Citadel received
the push. Look for a separate **Stack Applied** event to verify deployment.

![Stack Webhook Received activity with the GitHub delivery ID, repository, branch and commit for a queued push](../../../public/screenshots/webhook-activity.png)
![Stack Webhook Received activity with the GitHub delivery ID, repository, branch and commit for a queued push](../../../public/screenshots/webhook-activity-dark.png)

Routine no-ops do not create activities: unchanged commits or images, pushes
skipped by path filters, filtered branches, and unsupported provider events. Their HTTP response
still includes `status: "noop"`, a request id, and the reason, which can be checked
in the provider's delivery history. Resource check status still updates where
applicable.

Execution results remain in their resource's run or operation history.

Every delivery activity uses the same severity rules:

- **Success**: work was queued or the configured update notification was handled.
  This is delivery success, not a successful build, deployment, script, or backup.
- **Information**: a configuration skip, such as disabled updates or a stack pinned
  to a commit.
- **Warning**: delivery could not proceed because of a repository mismatch, missing
  entitlement, busy resource, changed configuration, or unavailable dependency.
  Unrecognized skip reasons also produce warnings.
- **Failure**: authentication, validation, synchronization, or dispatch failed.

The activity summary shows the outcome reason.

Webhook alerts are reserved for failures that need attention:

- `WebhookAuthenticationFailed`: a configured webhook target was found, a secret was configured, and authentication failed.
- `WebhookDispatchFailed`: the webhook authenticated, but Citadel refused dispatch because the payload or configuration was inconsistent.
- `WebhookGitRepoSyncFailed`: a repository webhook queued sync, but the Git sync failed later.
- `WebhookStackGitDeployFailed`: a stack webhook dispatched deploy, but materialization or stack apply failed.

Normal no-op outcomes such as branch mismatch, no relevant path changes, no new commit, or unsupported provider event type do not create alert noise.

## Provider Setup Checklist

Use this checklist for Git providers:

1. Save the Citadel resource first so it has an id.
2. Enable Webhook on the resource.
3. Select the provider and authentication format.
4. Generate or enter a secret.
5. Set a branch filter when only one branch should trigger the resource.
6. Save the resource.
7. Copy the listener URL.
8. Paste the URL into the provider webhook settings.
9. Configure the same secret in the provider.
10. Select the push event.
11. Send a test delivery from the provider.
12. Check Citadel activity, action runs, or backup runs.

For Generic / CI, select that provider, keep the generated secret safe, send it as an `Authorization: Bearer` header, and use the copied `generic` listener URL. A push event setting is not required.

## Troubleshooting

Webhook target not found:

- The resource id in the URL is wrong.
- The webhook is disabled.
- The resource type or execution segment is wrong.
- The stack is not Git-backed.

Webhook authentication failed:

- The provider secret does not match the Citadel secret.
- The wrong provider/authentication format is selected.
- GitLab signed webhook headers are missing or expired.
- The provider is sending a token header while Citadel is configured for signed webhook mode, or the reverse.
- A Generic / CI caller omitted the `Authorization: Bearer` header or used a different token.

Webhook accepted but no work happened:

- The event was not a push event.
- The branch did not match the branch filter.
- A Git stack is pinned to a commit.
- The [Git Stack path filter](#git-stack-webhooks) skipped a push with no watched changes.
- The repository payload does not match the linked repository.
- The backup policy is disabled or already has an active run.
- A managed Service has update checks disabled, has not been deployed once, or does not use an external tagged image.

Provider cannot reach Citadel:

- Confirm the public Citadel base URL is correct.
- Confirm `/listener/*` is reachable from the provider.
- Confirm reverse proxy routing allows POST requests to `/listener/*`.
- Confirm request bodies up to 1 MB are allowed.

### Saved webhook credentials

Saved webhook secrets cannot be revealed. Copy a newly generated secret to the
sender before saving. To replace it later, rotate the secret and update the sender.
An enabled webhook must have a nonempty secret.
