---
title: "Alert rules"
description: "Configure alert rules, delivery channels, evaluation, and recovery behavior."
---

Alert rules record operational events and notify the people responsible for the
affected resources. Start with the built-in rules, then tune them when you know
which conditions need attention.

Users with Read permission can view a rule's configuration. Changing its settings
requires Write permission; configuration controls are disabled for read-only users.

Notifications are delivered through notification channels. The Citadel server image includes notification delivery support, so normal Docker installs do not need any extra notification service.

## Browse rules

Rules are grouped automatically by resource type; **Applies to** limits which
specific resources a rule covers. Expand a group to see its rules. Filter by
severity or channel beside **Add Rule**, or search by name or ID.
Group counts describe enabled/disabled configuration, not active incidents, and
retain the group's totals when filters narrow its rows. Select individual rules
or use a group checkbox to select all its matching rules, including collapsed
children. Bulk actions apply to rules only. Expanded groups are remembered in this
browser when you return to the page; selected rules are not.

## Receive your first notification

1. [Set up and test a channel](#notification-channels) for your destination.
2. Assign it to an enabled built-in rule, such as **Platform Unreachable**.
3. When a matching condition occurs, find the event in **Alerts** and confirm
   the message arrives.

The channel test checks delivery using the dialog's values. It does not test
the rule's scope, thresholds, or cooldown. You can test delivery without
interrupting a production Platform.

Community includes the built-in system rules and notification channels. Creating
custom rules and changing advanced rule behavior require Advanced Alerting.
The provider setup below explains where to obtain each destination URL. See
[License Availability](#license-availability) for the full feature breakdown.

## Respond to an alert

Users with the built-in **Viewer** or **Operator** role can read alert events for
resources they can currently open. This applies to **Alerts**, the notification bell and
dashboard alerts. The bell counts unresolved events, including acknowledged
ones. Removed resources and instance-wide events have no readable owner
through these roles. Core and Agent update notices require an administrator.

Neither role alone can acknowledge or resolve events, inspect or edit alert rules,
or manage delivery channels. [Other grants](/guides/access-control) can add
permissions.

1. Open **Alerts**, leave **Unresolved only** enabled, and select the alert type
   in a row to open its details.
2. Read **Alert history** for the trigger, any acknowledgement and the resolution
   time and note. **Info** contains the original alert data. Follow the resource
   link and inspect its current state, operation history, and relevant logs.
3. If you have permission, select **Acknowledge** while investigating. The event remains unresolved.
4. Correct the cause, then verify recovery on the resource: fresh Platform
   readings, a successful operation, or a working application endpoint.
5. If you have permission, select **Resolve** if the event remains open after recovery. Turn off
   **Unresolved only** to find resolved events later.

An alert can close before anyone acknowledges it. Both **Active** and
**Acknowledged** alerts appear under **Unresolved only**.

```mermaid
flowchart LR
    accTitle: An alert can resolve with or without acknowledgement
    accDescr: An active alert stays open when acknowledged. Either an active or an acknowledged alert can resolve manually or through an applicable recovery or superseding event.
    Active[Active] -->|Acknowledge| Investigating[Acknowledged]
    Active -->|Resolve| Resolved[Resolved]
    Investigating -->|Resolve| Resolved
```

**Acknowledge** and **Resolve** update the record without changing the
workload or retrying failed jobs. Citadel can close an alert when it
observes recovery, for example when a Platform comes back online, or
when a newer update alert supersedes it. A historical failed operation
can still need manual resolution after a successful retry.

For example, a host security update alert can show **Resolved automatically**
after a successful PackageKit check reports zero pending security updates.
That check cannot establish whether a package was installed, withdrawn or
reclassified. Check the host's package manager history to confirm an installation.
Older alerts retain the resolution note recorded at the time.

Stack and Deployment **update available** alerts resolve when Citadel verifies
that the advertised image or Git commit has been applied. An image check can
confirm the same content on the workload's platforms even when the registry
and deployed digests differ.
Pulling an image alone does not update the workload.

If a Git revision cannot be deployed because its configuration is missing or
its source is unsupported, the warning closes when a later check or a successful
branch deployment confirms that no Git update remains pending. The resolution
note records that the unavailable revision is no longer pending. An image-only
redeploy preserves a pending Git warning.

A Stack image tag can move again before you redeploy. In that case, Citadel
checks that the service still uses the same tag, its deployed digest has changed
since the alert opened, and its image is up to date. Once Citadel verifies every
service in the alert, it closes the alert and records that the target changed.
If the check after redeployment fails, run **Check for updates** on the Stack
to retry verification. Scheduled checks use the time the registry tag was
observed. Reusing an older cached result cannot confirm that a tag changed again.
If a rollback makes an advertised image pending again before the alert closes,
the alert stays open.

A newer pending target can supersede an older update alert. **Superseded by a newer
available update** means the target changed, not that an update was installed.
Repeated detection of the same open target preserves its acknowledgment without
sending another notification. Resolving an alert manually does not suppress a
future alert for an update that is still pending. Separate failed-operation alerts
may still need manual resolution.

Use [Platform monitoring](/operations/platform-monitoring) to investigate
capacity alerts and [Troubleshooting](/operations/troubleshooting) for
connection or application failures. Alert details describe the condition; they
are not a per-channel delivery receipt.

## Before You Start

Channel URLs often contain webhook IDs, tokens, or bot credentials. Citadel encrypts
each saved URL with the instance secrets encryption key. The API omits the URL from
channel responses. Keep your own copy in a password manager.

When editing a channel, leave **Channel URL** blank to keep the current destination.
Enter a URL to replace it, change the channel type, or send a test notification.
Testing uses the value you entered. Select **Save** to use it for future deliveries.
If Citadel cannot decrypt a saved URL, you can still edit the channel and replace
the URL. Pending retries use the replacement.

Use a separate webhook or bot token for Citadel when the destination service supports it. If the URL is exposed later, you can revoke only the Citadel webhook or token without breaking other integrations.

## Notification Channels

1. Open **Configuration → Alert Rules** and select **Add Channel** in the
   **Notification Channels** section.
2. Enter a descriptive **Name**, such as `Operations email`.
3. Select the **Type** and enter the **Channel URL** using the matching setup below.
4. Leave **Is Active** enabled to allow alert delivery.
5. Select **Send Test Notification** and check the destination for the message.
6. Select **Save**. Testing uses the values in the dialog; it does not save the channel.
7. Open a rule, select the channel under **Notification Channels**, enable the
   rule, and save it.

A saved channel does not receive alerts until it is assigned to an enabled rule.
You can reuse a channel across rules or select several channels for one rule.
Notifications are sent by the Citadel server, so the destination must be reachable
from the server's container.

## Channel URL Format

The channel URL tells Citadel which service to use and which token, webhook, topic, or chat to send to.

Most URLs follow this shape:

```text
service://credentials@destination/path?options
```

Replace placeholder values such as `<token>`, `<webhook-id>`, and `<chat-id>` with the values from the destination service. If a token contains special URL characters such as `@`, `/`, `?`, `&`, or `#`, URL-encode that value before saving it.

## Configure Common Channels

Citadel uses [Shoutrrr](https://github.com/nicholas-fedor/shoutrrr) service URLs.
Select the matching **Type** in Citadel, then enter the URL described below.
The screenshots show Citadel's actual forms with demonstration values; replace
all example credentials and destinations with your own.

On channels that support titles, Citadel includes the severity, resource
name and condition. For example, a failed backup can appear as
`[Critical] nightly-backup · Backup failed`.

### Email (SMTP)

Select **Email** to deliver notifications through an SMTP server.

1. Obtain your provider's SMTP hostname, port, credentials, and an authorized
   sender address. Use an application password if your provider requires one.
2. Enter the sender in `from` and the recipient in `to`.
3. For port **587** with required STARTTLS, use:

```text
smtp://<username>:<password>@<smtp-host>:587/?from=alerts@example.com&to=ops@example.com&requirestarttls=yes
```

For port **465** with implicit TLS, use:

```text
smtp://<username>:<password>@<smtp-host>:465/?from=alerts@example.com&to=ops@example.com&encryption=ImplicitTLS
```

The packaged Shoutrrr 0.22.1 client can continue without encryption if
the server does not offer STARTTLS. Keep `requirestarttls=yes` on port 587
to stop delivery in that case. Keep certificate verification enabled.

Use the port and authentication method specified by your provider. Add
`&auth=Login` if it requires LOGIN authentication. Separate multiple recipients
with commas: `to=ops@example.com,oncall@example.com`.

URL-encode credentials before inserting them: a username of `alerts@example.com`
becomes `alerts%40example.com`, and a password containing `#` uses `%23`.

See the [SMTP reference](https://github.com/nicholas-fedor/shoutrrr/blob/v0.22.1/docs/services/email/smtp/index.md)
for additional authentication and sender options.

![Citadel notification channel dialog with Email selected and an example SMTP URL](../../../public/screenshots/notification-channel-email.png)

Select **Send Test Notification**, check the recipient's inbox and spam folder,
then **Save** and assign the channel to a rule.

### Discord

In Discord:

1. Open the server settings.
2. Go to `Integrations -> Webhooks`.
3. Create a webhook for the target channel.
4. Copy the webhook URL.

Discord webhook URLs look like:

```text
https://discord.com/api/webhooks/<webhook-id>/<webhook-token>
```

In Citadel:

- Type: `Discord`
- Channel URL:

```text
discord://<webhook-token>@<webhook-id>
```

The token goes before `@`; the numeric webhook ID goes after it. Keep the webhook
in a channel intended for operational notifications.

![Citadel notification channel dialog with Discord selected and a demonstration webhook URL](../../../public/screenshots/notification-channel-discord.png)

Select **Send Test Notification** and confirm the message appears in the chosen
Discord channel. Then **Save** and assign it to a rule.

Citadel keeps the title, summary and link together in one Discord card
for short alerts. It sets `splitLines=false` when sending, including for
existing channels. Long messages can still split at the sender's size limit.

### Microsoft Teams

1. Create a Power Automate workflow with the **When a Teams webhook request is
   received** trigger and an action that posts to the desired Teams channel.
2. Copy the generated workflow webhook URL.
3. Percent-encode the **entire** URL, including its query string, and use it as
   the `host` parameter below.
4. Select **Teams** in Citadel.

```text
teams://?host=<percent-encoded-workflow-url>
```

For example, `https://` becomes `https%3A%2F%2F`, `?` becomes `%3F`, and `&`
becomes `%26`. Do not paste the unencoded workflow URL after `host=`: its query
parameters would be interpreted as notification options.

The bundled sender uses workflow webhooks. Replace existing legacy
`teams://group@tenant/...` configurations with this format. See the
[Teams reference](https://github.com/nicholas-fedor/shoutrrr/blob/v0.22.1/docs/services/chat/teams/index.md)
for a complete conversion example.

Test the channel, confirm the workflow posts the message, then save and assign it.

### Slack

In Slack:

1. Create a Slack app or open an existing app.
2. Enable incoming webhooks.
3. Add a webhook to the target channel.
4. Copy the webhook URL.

Slack webhook URLs look like:

```text
https://hooks.slack.com/services/<token-a>/<token-b>/<token-c>
```

In Citadel:

- Type: `Slack`
- Channel URL:

```text
slack://<token-a>/<token-b>/<token-c>
```

Keep the three path segments in the same order, and omit `/services/`.
Test the channel and confirm the message arrives before saving and assigning it.

You can include a bot name:

```text
slack://citadel@<token-a>/<token-b>/<token-c>
```

### Telegram

In Telegram:

1. Create a bot with BotFather.
2. Copy the bot token.
3. Add the bot to the target chat, group, or channel.
4. Use a numeric chat ID for a private chat or group, or an `@username` for a
   public channel. An invite link is not a chat ID.

For help finding IDs, follow the
[Telegram setup reference](https://github.com/nicholas-fedor/shoutrrr/blob/v0.22.1/docs/services/chat/telegram/index.md).
Give the bot permission to post in the destination.

In Citadel:

- Type: `Telegram`
- Channel URL:

```text
telegram://<bot-token>@telegram?chats=<chat-id>
```

For a public channel username:

```text
telegram://<bot-token>@telegram?chats=@channel-name
```

### ntfy

1. Choose your ntfy server and topic.
2. Subscribe to that same server and topic in your ntfy app or web client.
3. Select **Ntfy** in Citadel and configure its publishing URL.

For a public ntfy topic:

- Type: `Ntfy`
- Channel URL:

```text
ntfy://ntfy.sh/<topic>
```

For a protected ntfy server:

```text
ntfy://:<access-token>@<ntfy-host>/<topic>
```

### Gotify

In Gotify:

1. Create an application.
2. Copy the **application** token for sending messages.
3. Open a Gotify client connected to the same server so you can verify delivery.

In Citadel:

- Type: `Gotify`
- Channel URL:

```text
gotify://<gotify-host>/<application-token>
```

### Generic Webhook

Use a generic webhook when the receiver accepts a normal HTTP request with JSON.

In Citadel:

- Type: `Generic`
- Channel URL:

```text
generic://<host>/<path>?template=json
```

Example:

```text
generic://hooks.example.com/citadel/alerts?template=json
```

The JSON template sends `title` and `message` fields. Confirm the receiver accepts
this payload; an arbitrary webhook may require different fields or headers. See
[Generic webhook options](https://github.com/nicholas-fedor/shoutrrr/blob/v0.22.1/docs/services/specialized/generic/index.md)
for customization.

## Supported Channel Types

These are the channel URL patterns supported by the Alert Rules page:

| Destination | URL format |
| --- | --- |
| Bark | `bark://<device-key>@<host>` |
| Discord | `discord://<webhook-token>@<webhook-id>` |
| Email | `smtp://<username>:<password>@<host>:587/?from=<sender>&to=<recipient>&requirestarttls=yes` |
| Generic | `generic://<host>/<path>?template=json` |
| Gotify | `gotify://<gotify-host>/<token>` |
| Google Chat | `googlechat://chat.googleapis.com/v1/spaces/<space>/messages?key=<key>&token=<token>` |
| IFTTT | `ifttt://<key>/?events=<event>&value1=<value>` |
| Join | `join://citadel:<api-key>@join/?devices=<device>` |
| Lark | `lark://<host>/<token>?secret=<secret>` |
| Mattermost | `mattermost://<username>@<mattermost-host>/<token>/<channel>` |
| Matrix | `matrix://<username>:<password>@<host>:<port>/?rooms=<room>` |
| ntfy | `ntfy://:<access-token>@<host>/<topic>` |
| OpsGenie | `opsgenie://<host>/<token>?responders=<responder>` |
| Pushbullet | `pushbullet://<api-token>/<device-or-channel>` |
| Pushover | `pushover://citadel:<api-token>@<user-key>/?devices=<device>` |
| Rocket.Chat | `rocketchat://<username>@<rocketchat-host>/<token>/<channel>` |
| Signal | `signal://<host>/<source-phone>/<recipient>` |
| Slack | `slack://<botname>@<token-a>/<token-b>/<token-c>` |
| Teams | `teams://?host=<percent-encoded-workflow-url>` |
| Telegram | `telegram://<bot-token>@telegram?chats=<chat-id>` |
| WeCom | `wecom://<key>` |
| Zulip Chat | `zulip://<bot-email>:<bot-key>@<zulip-domain>/?stream=<stream>&topic=<topic>` |

## Configure A Seeded System Rule

Community administrators can configure a rule installed by Citadel:

1. Open `Configuration -> Alert Rules`.
2. Select a seeded system rule.
3. Enable or disable the rule.
4. Select one or more notification channels.
5. Save the rule.

An enabled rule continues creating in-app alert events when it has no channel.
Selecting an active channel also enables external delivery.

Changing severity, cooldown, thresholds, required matches, quiet hours, or
resource scope requires Team's Advanced Alerting capability.

## Create A Custom Alert Rule

Creating a custom alert rule requires Team's `Advanced Alerting` capability.

Select:

```text
Configuration -> Alert Rules -> Add Rule
```

Set:

- `Alert Type`: condition that produces the alert. This is fixed after the rule is created.
- **Name** helps you identify the rule in Alert Rules and workflow selectors.
- `Status`: enabled rules can trigger; disabled rules are ignored.
- `Severity`: default severity for alert events created by this rule.
- `Cooldown`: minimum time before the same rule can trigger again for the same resource.
- `Applies to`: optional resource scope. Leave empty to apply to all matching resources.
- `Notification Channels`: external destinations that should receive notifications.
- `Quiet Hours`: daily or weekly windows where matching alerts are suppressed.

Alert events are still recorded in Citadel even when no notification channel is selected. External notifications are only sent when the rule has at least one active channel.

## Threshold Rules

`PlatformCpuHigh`, `PlatformRamHigh`, and `PlatformDiskHigh` are threshold rules.

They require:

- `Threshold`: percentage that must be reached or exceeded.
- `Required Matches`: number of consecutive checks required before the alert fires.

For example, a threshold of `90` with **Required Matches** set to `3` requires
three consecutive evaluated readings at or above 90%. CPU and RAM evaluations
use smoothed samples; the count is not a duration in seconds or a count of
browser chart updates. A reading below the threshold resets the count.

### Overlapping rules and cooldown

For the same alert type and resource, Citadel selects the highest-severity
matching rule. Only that rule can trigger for that observation; a rule still
waiting for required matches or cooldown does not fall back to a lower-severity
match. Attach the intended channels to each severity you use.

An existing open incident prevents duplicate events for the same condition.
**Cooldown** limits how soon a new event can be created for the rule and resource;
it is not a reminder interval for an unresolved alert.

## Quiet Hours

Quiet hours skip rule evaluation during planned maintenance or noisy time windows.
They suppress new in-app events as well as external notifications. Existing
events remain visible, and automatic recovery is evaluated after quiet hours
end when a new observation arrives.

Each quiet hour has:

- `Daily` or `Weekly` schedule
- start time
- end time
- timezone
- optional description

Quiet hours are evaluated using the selected timezone. Overlapping quiet-hour windows are not allowed.

## Alert Types

Choose a type based on the condition you need to investigate:

| Area | Alert types |
| --- | --- |
| Platform capacity | `PlatformCpuHigh`, `PlatformRamHigh`, `PlatformDiskHigh` |
| Host package monitoring | `PlatformHostSecurityUpdatesAvailable` (enabled by default), `PlatformHostUpdateChecksStale` (opt-in) |
| Platform availability and inventory | `PlatformUnreachable`, `PlatformVersionMismatch`, `UnmanagedContainerCreated` |
| Deployment | `DeploymentImageUpdateAvailable`, `DeploymentAutoUpdated`, `DeploymentAutoDeployFailed`, `DeploymentConfigurationResolutionFailed` |
| Swarm Service | `SwarmServiceOperationFailed` |
| Stack images and services | `StackImageUpdateAvailable`, `StackAutoUpdated`, `StackAutoDeployFailed`, `StackServiceAutoUpdated`, `StackServiceAutoDeployFailed` |
| Stack drift | `StackDriftDetected`, `StackDriftAutoReconciled` |
| Stack Git and configuration | `StackGitUpdateAvailable`, `StackGitAutoUpdated`, `StackGitAutoDeployFailed`, `StackConfigurationResolutionFailed` |
| Webhook | `WebhookAuthenticationFailed`, `WebhookDispatchFailed`, `WebhookGitRepoSyncFailed`, `WebhookStackGitDeployFailed` |
| Scripts | `ScriptRunFailed` |
| Workflow | `WorkflowSucceeded`, `WorkflowFailed`, `WorkflowCancelled`, `WorkflowUnconfirmed` |
| Backups | `BackupRunFailed` |
| Builds | `BuildRunFailed`, `BuildAgentPoolUnavailable` |
| License | `LicenseEnteredGracePeriod`, `LicenseExpired` |

`PlatformVersionMismatch` compares the Platform Agent's full release version with
Core, including patch and prerelease identifiers. For example, Core `0.1.1` with
Agent `0.1.0`, or `0.1.1` with `0.1.1-dev.1`, matches this condition. Build metadata
after `+` is ignored. The condition clears when a new Platform metrics observation
reports a matching version. Platforms without a reported Agent version are skipped.

`BuildAgentPoolUnavailable` uses an **Unavailable grace period (seconds)** threshold,
rather than a percentage. See [Build Pool availability](/resources/build-pools#build-pool-connection-and-availability)
for the built-in rule's grace period and recovery behavior.

`BackupRunFailed` handles eligible scheduled and webhook-triggered runs that
fail, time out, are interrupted, or are rejected when **Alert on failure** is
enabled on the backup policy. Manual runs and deliberate cancellation are
excluded. Each failed run is a separate incident with a link to its logs;
reprocessing the same result does not create another incident. Configure channels
on the seeded **Backup Run Failed** rule as described above. See
[backup alerts](/resources/backups#alerts).

### Workflow outcomes

The **Workflow** group includes four built-in rules. Each starts enabled
without channels. A run uses only the rule explicitly selected for its
final outcome. Leaving all four selections empty runs the workflow silently.
The notification includes the target name, outcome, workflow name, duration
and a summary of what happened. For example, cancelling a backup produces
`[Info] workflow-test · Workflow cancelled` with the message
“Backup cancelled. Deployment skipped.” On Discord, **View alert** opens
the shared alert. Independent monitoring rules can still send their own alerts.

With Advanced Alerting, you can create another rule for the same outcome
with different channels, severity, Stack scope, cooldown or quiet hours.
For example, route production failures to the on-call team and test failures
to a development channel. The selected rule takes precedence even if another
rule has higher severity.

Citadel checks the selected rule again when the run finishes. A disabled
rule, changed scope, quiet hours or cooldown can suppress an alert.
Deleting a selected rule or revoking access can prevent alert creation.
The run keeps its original outcome in all these cases.

**Alert created** means Citadel recorded the event. **View alert** opens
its details. Deleting a custom rule removes its events and their links
from run details. The run still records that Citadel created the alert.
Each active channel receives a separate delivery job.
Informational workflow events close immediately so they stay out of the
unresolved count. Turn off **Unresolved only** in **Alerts** to see them.
Warning and Critical events stay open for investigation.

For workflows with a backup, the protected Stack determines the alert
scope. Otherwise, choose an unrestricted Workflow rule. If all actions
target one Script, Deployment or Stack, the event belongs to that
resource. With several independent targets, the event belongs to the
workflow and shares its cooldown across runs. Access to just one of
those resources does not grant access to the event.

Channel messages link to the alert so teammates with access can open it. **View workflow run** appears in the
alert for the initiating account while the run is retained and all
referenced targets remain accessible.

If a run was already backing up, deploying or checking health when you
upgraded from direct channel notifications, it continues with a
**Notification skipped during upgrade** notice. Check the result in
**Workflows** and select rules for future runs.

## Recommended Rules

Creating the custom rules in this section requires Team's Advanced Alerting
capability. Community administrators can instead attach notification channels
to the corresponding seeded system rules.

For platform availability:

- Type: `PlatformUnreachable`
- Severity: `Critical`
- Cooldown: `300` to `900` seconds
- Scope: production platforms
- Channels: operations Discord, Teams, or incident channel

For sustained resource pressure:

- Type: `PlatformCpuHigh` or `PlatformRamHigh`
- Severity: `Warning`
- Threshold: `85` to `95`
- Required Matches: `3` or higher
- Cooldown: `900` seconds or higher

For failed scripts:

- Type: `ScriptRunFailed`
- Severity: `Warning` or `Critical`
- Scope: important actions
- Channels: the team that owns the action

For deployment or stack failures:

- Type: `DeploymentAutoDeployFailed`, `StackAutoDeployFailed`, or `StackGitAutoDeployFailed`
- Severity: `Critical`
- Scope: production resources
- Channels: deployment owners

For failed Swarm Service operations:

- Type: `SwarmServiceOperationFailed`
- Severity: `Critical`
- Scope: production Swarm Services
- Channels: service owners

## Troubleshooting

If the test notification fails:

- Check that the channel URL matches the format for the selected channel type.
- Check that the Citadel server has outbound network access to the destination service.
- URL-encode special characters in tokens, webhook IDs, or path values when required.
- Confirm the webhook, bot token, or destination channel still exists.
- For email, check the SMTP credentials, sender authorization, port, and TLS settings.
  If the test succeeds but the inbox is empty, check spam filtering and the mail provider's delivery logs.

If Citadel records alert events but sends no notification:

- Check that the rule had the intended active channel assigned when the event
  was created. Assigning a channel later does not resend existing events.
- Test the channel again and check the destination's delivery or workflow logs.
- Delivery is asynchronous and failed sends are retried, up to eight attempts.
  An event in **Alerts** does not prove that the external message arrived.
- Check Citadel server logs for delivery-worker errors if channel tests succeed
  but new matching events still produce no messages.

If a rule does not trigger:

- Make sure the rule is enabled.
- Check that the selected resources in `Applies to` include the resource you expect.
- Check quiet hours, cooldown, and whether the same condition already has an
  open incident. A higher-severity matching rule can also take precedence.
- For CPU, RAM, and disk rules, confirm fresh readings meet the threshold and
  required match count. Missing metrics are not evidence of recovery.
- For stack, deployment, webhook, and scripts rules, confirm the underlying feature is enabled and producing events.
- For custom rules, confirm **Advanced Alerting** is available.

If alerts are too noisy:

- Increase cooldown.
- Increase required matches for CPU, RAM, and disk rules.
- Limit the rule to specific resources.
- Add quiet hours for maintenance windows.

## License Availability

Community includes:

- notification channel creation, testing, update, enablement, and deletion
- every supported notification destination type
- in-app alert events
- Citadel's seeded system alert rules
- enabling or disabling seeded system rules
- assigning notification channels to seeded system rules
- external delivery when a seeded system rule triggers

Community has no license-enforced notification-channel count limit.

Team's `Advanced Alerting` capability adds:

- custom alert-rule creation
- custom conditions and rule behavior
- quiet hours
- cooldown changes
- threshold and required-match changes
- severity changes
- resource-specific scoping

A seeded system rule is installed by Citadel and owned by the Citadel system
actor. In Community, you can change its enabled status and notification-channel
assignments. Changing its other fields requires Advanced Alerting.

If a Team license expires after its grace period, custom rules pause.
Notification channels remain configured, and seeded system rules continue
sending in-app and external notifications.

## Citadel update availability

Community and Team include two enabled **Info** rules:

- **Core Update Available** appears when a successful official release check finds a newer version in your release channel, including installations updated manually. It shows the running and available versions and links to **Administration → Updates**. The notice does not mean the release is approved or compatible with your installation; in-app installation still requires verification and approval.
- **Agent Updates Available** combines eligible registered Agent installations into one alert. Multiple resource connections to the same installation count once. It lists Agent names and versions and links to **Administration → Updates**.

Repeated checks for the same release do not send another notification. Agent summaries refresh as installations are updated; a newer target release supersedes the previous alert. Core alerts resolve once the running Core reaches or exceeds the advertised version, and Agent alerts resolve when no registered installation still needs that update. Failed checks, failed updates, and unavailable version observations do not establish that an update was installed. Previously advertised Agents awaiting confirmation keep the alert open without counting as newly available updates.

These update alerts are visible only to administrators. They create in-app alerts without a notification channel. To receive external notifications, explicitly assign an existing channel in **Configuration → Alert Rules**. Community supports channel assignment for these built-in rules; no Updates-page setting is needed.
