---
title: "Webhooks"
description: "Configure provider and shared-secret webhooks for supported Citadel resources."
---

Webhooks let external systems notify Citadel through a public listener URL. Citadel uses webhooks to trigger resource-owned actions such as syncing a Git repository, deploying a Git stack, queuing a build, running a script, queuing a backup policy, or checking a managed Swarm Service image for updates.

Citadel does not have a separate "Webhook" resource page. Webhook settings live on the resource that will be triggered.

## Connect an external trigger

A webhook lets another service request an operation in Citadel. The sender must
reach your Citadel API address, not this documentation website.

1. Open the target repository, Stack, Build Project, Action, backup policy, or managed Swarm Service.
2. Configure its webhook, choose the provider, and copy its listener URL and authentication settings.
3. Add those settings to the sending service and select only the events you need.
4. Send a test event and check Citadel's Activities or run history.

Receiving an event and executing an automatic operation are separate results.
Execution can require Automated Operations or Operational Guardrails; check the
requirements below. Keep webhook secrets private.

## License Availability

Community can receive and authenticate repository webhooks, synchronize source,
detect changes, and show pending updates.

Team's `Automated Operations` capability is required when a webhook starts a
mutating operation:

- deploy a Git stack
- queue a build
- run a script
- queue a backup policy
- check or automatically apply a managed Swarm Service image update
- start a deployment or stack apply

Webhook reception and authentication are not themselves paid. Without
`Automated Operations`, Citadel may accept the request and record or synchronize
the change, but it must not start the mutating operation.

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
| Git stack | `stack` | `deploy` | Queue or run Git stack update/deploy behavior; execution requires Automated Operations |
| Build project | `build` | `run` | Queue a build run; execution requires Automated Operations |
| Scripts | `script` | `run` | Queue a script run; execution requires Automated Operations |
| Backup policy | `backup-policy` | `run` | Queue a backup run; execution requires Automated Operations |
| Managed Swarm Service | `swarm-service` | `update` | Check the configured external image tag and follow the Service update behavior |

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
  -d '{"branch":"main","commitSha":"abc123","changedPaths":["src/app.cs"]}' \
  https://citadel.example.com/listener/generic/repo/<resource-id>/pull
```

The JSON body is optional. Citadel recognizes `branch`, `commitSha` (or `commit`), `repository`, and `changedPaths` when the target action uses Git metadata. When metadata is omitted, Citadel uses the saved resource identity and configured branch. `Idempotency-Key` is recorded for diagnostics; resource processing locks remain the retry-safety boundary.

The listener queues Stack deliveries that omit a commit SHA. When a delivery omits changed paths, the worker compares the installed revision with the configured branch head, even if the delivery includes a SHA. The check runs once the Platform is online and an Apply slot is free. Force deploy skips the path comparison. New deliveries coalesce into one follow-up during a branch check. If a manual Apply finishes during that check, Citadel rechecks the branch before deploying. An unchanged branch leaves a manually stopped Stack stopped.

After a failed Apply, another delivery without a SHA keeps the scheduled retry time and attempt count. At retry, Citadel checks the branch again. A new revision gets its own retry budget. If an Apply partially changed the running Stack, a push back to the last successful commit can deploy it again.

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

Deploying from a Git stack webhook requires `Automated Operations`. Community
can still receive the webhook, synchronize the repository, and report a pending
update.

Web editor stacks do not support stack deploy webhooks. Use a script webhook if you need a custom trigger for a web editor stack.

Behavior:

1. Citadel validates the provider, secret, branch, and repository identity.
2. Citadel rejects pinned Git stacks because the configured commit is intentionally immutable.
3. Citadel checks whether the push affects the stack.
4. Citadel applies the stack update behavior:
   - `Disabled`: no deployment.
   - `Notify`: queue repository sync and mark/update Git source state.
   - `StackAutoDeploy`: deploy the stack when relevant paths changed.
   - `ServiceAutoDeploy`: treated as stack-level Git source deployment.

For monorepos, Citadel uses changed paths from the provider payload when available. If the provider payload does not include changed paths, Citadel syncs the repository and compares the previous deployed commit with the new branch head.

Git stack webhook deploy still validates:

- stack is Git-backed
- stack is not pinned
- branch matches
- repository identity matches, when provider metadata is present
- changed paths are relevant, unless force deploy is enabled

For Git stack setup, see [Git Stacks](/resources/stacks/git).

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

Script webhooks queue an action run.

Queueing the action requires `Automated Operations`.

Use this when an external Git provider or another system should trigger a small Citadel script.

Behavior:

1. Citadel validates provider authentication and optional branch filter.
2. Citadel queues the action run with trigger `Webhook`.
3. The raw webhook body becomes the run arguments payload.
4. The action runs as the configured **Run as** User or Service Account.

If the payload is not a JSON object, Citadel wraps it as:

```json
{
  "payload": "raw payload"
}
```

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
- `Notify only` records and streams whether a newer digest is available.
- `Auto deploy` starts the normal durable Service Apply path only when the digest changed and the required license capabilities are available.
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

Routine no-ops do not create activities: unchanged commits or images, unrelated
paths, filtered branches, and unsupported provider events. Their HTTP response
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
- A Git stack push did not change any watched paths.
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
