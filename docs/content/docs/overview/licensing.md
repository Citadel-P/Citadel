---
title: "Licensing"
description: "Understand Citadel source licensing, Community and Team capabilities, and product-license behavior."
---

Citadel is source-available under **Elastic License 2.0 (ELv2)**, not
OSI-approved open source. **Community is free for personal self-hosting and
internal business production use**, without a paid product key or
product-license-enforced resource-count quotas. **Team** adds paid capabilities;
Enterprise is not currently generally available.

- [Source license and restrictions](#source-licensing-and-product-entitlements)
- [Edition comparison](#edition-comparison)
- [Community commitment](#community-commitment)
- [Install or manage a product key](#install-or-replace-a-license)

Three separate concepts apply:

| Concept | What it governs |
| --- | --- |
| Source license | ELv2 governs the covered software. Public source access does not mean unrestricted use. |
| Product key | A signed key activates its included paid capabilities. Community needs no paid key. |
| Community commitment | A product policy protecting established free workflows, transparency, and user control. It is not a new source license. |

## Source Licensing and Product Entitlements

Unless separately identified, Citadel-authored Core, Agent, frontend and feature
implementations in this revision are offered under the
[Elastic License 2.0](https://github.com/Citadel-P/Citadel/blob/d42c63cf3a340078ede7530f07ab36d416a0f0f2/LICENSE)
(`Elastic-2.0`). Citadel is **source-available, not OSI-approved open source**.
ELv2 permits use, modification and redistribution subject to its conditions.
In particular, it restricts:

- providing the software to third parties as a hosted or managed service that
  gives them access to a substantial set of its features or functionality;
- moving, changing, disabling or circumventing license-key functionality, or
  removing or obscuring functionality protected by a license key;
- altering, removing or obscuring the licensor's licensing, copyright or other
  notices.

Recipients of copies must receive the license terms, and modified copies must
carry prominent modification notices. The full LICENSE controls these rights;
this summary does not replace it or introduce additional restrictions.

Community is free for personal self-hosting and internal business production
use under ELv2. A company does not need Team merely because it is a company.
Team product keys enable paid capabilities; they do not waive ELv2 or grant
hosted-service rights. The source license does not provide a signed Team key.

Consultant setup work and internal use by service providers are not the same
as selling customer access to substantial Citadel functionality as a hosted
service. See [commercial plans and partner scenarios](https://github.com/Citadel-P/Citadel/blob/d42c63cf3a340078ede7530f07ab36d416a0f0f2/COMMERCIAL-LICENSING.md)
for examples and separately negotiated permissions. A Team key alone is not
a hosting or reseller agreement.

Third-party material retains its own licenses. Known bundled-data notices
include [Unicode-3.0](https://github.com/Citadel-P/Citadel/blob/d42c63cf3a340078ede7530f07ab36d416a0f0f2/src/features/alerts/LICENSE.unicode)
and [MIT](https://github.com/Citadel-P/Citadel/blob/d42c63cf3a340078ede7530f07ab36d416a0f0f2/src/features/identity/src/authentication/common-passwords.LICENSE).
Official Core and Agent images carry the root license and these known notices;
they are not a complete inventory of third-party obligations.

Core and Agent images include the source license at `/app/LICENSE`. Third-party
license obligations still apply. Rights already granted for earlier copies are
not revoked.

## Edition Comparison

| Area | Community | Team | Enterprise |
| --- | --- | --- | --- |
| Availability | Included without a paid product key | Paid license | Not currently generally available |
| Intended for | Personal self-hosting and internal business production use | Teams needing unattended operations or advanced collaboration | Future organizational governance, resilience, and formal assurance |
| Resource counts | No license-enforced limits | No license-enforced limits | No license-enforced limits |
| Users and teams | Included | Included | Included |
| Workload security | Platform policies, findings and periodic checks. Administrators can remove retained overrides. | Pin individual protections and CPU or memory ceilings per workload | Team capability |
| Custom access control | Existing custom access and retained Service Accounts remain visible and removable after downgrade, but expansion, machine authentication, and run-as use are unavailable | Custom roles, scoped access, non-human identities, API tokens, and run-as execution | Team capability plus future organizational identity and access governance |
| Authentication | Local authentication, MFA, and existing OIDC | Same as Community | Future enterprise identity lifecycle, such as SCIM and enforced organizational SSO |
| Workflows | Visual and YAML editors, parallel steps, manual and scheduled runs, history and logs | Script event triggers | Team capabilities plus future approval policies |
| Scripts | Define, test, and run manually or on a schedule as a User on Core or a specific Agent | Automatic Agent selection, Service Accounts and webhook-triggered execution | Team capabilities plus future approval and change-control policies |
| Backups | Run on demand or on a schedule, manage policies and restore | Community plus webhook-triggered backups and Service Account execution | Team capabilities plus future governed and validated recovery workflows |
| Webhooks and GitOps | Receive and authenticate repository webhooks, synchronize source, and show pending updates | Automatically build, deploy, apply, run an action, or start a backup from a webhook | Future approval and organization-wide deployment policy |
| Build execution | Manual builds and scheduled Workflow builds on existing Local, Agent, and Edge Agent platforms. Build-pool configuration remains manageable | Execute builds through external build pools | Future governed elastic capacity and organizational build policy |
| Alerts | Seeded system rules, in-app notifications, external channels, and external delivery | Custom rules, quiet hours, cooldowns, thresholds, required matches, severity, and resource scoping | Future escalation, immutable delivery, and compliance integration |
| [Dashboards](/resources/dashboards) | Private dashboards and administrator-managed instance dashboards | Restricted dashboards and delegated editing through Dashboard permissions | Team capabilities |
| Drift and updates | Manual drift checks, reconciliation, updates, and rollback | Continuous drift monitoring, opt-in reconciliation, and auto-update safeguards | Future fleet-wide policy and remediation controls |
| Activity and audit | Local activity history | Local activity history | Future immutable audit delivery and compliance reporting |
| Citadel control plane | Single-instance operation | Single-instance operation | Future highly available control plane and validated recovery |
| Support | Documentation and community support | Commercial support according to the subscription | Future enterprise SLA, upgrade assistance, and incident response |

Enterprise entries describe the intended edition boundary, not currently
released features. The License page shows only capabilities implemented by the
running Citadel version and included in the installed license.

## Community Commitment

Established Community capabilities stay free in later supported releases.
The [Community commitment](/overview/community-commitment) records the
protected baseline, change-notice rules, security and upstream-retirement
qualifications, and portability limitations. It is a separate product policy;
it does not amend ELv2 or promise future open-source conversion.

## How Citadel Decides Access

Citadel enforces signed capabilities, not the edition name by itself. The
edition identifies the commercial package, while the capability list in the
installed license determines which paid workflows are enabled.

The License page lists the capabilities included in your installed key. A Team
or Enterprise label alone does not enable capabilities absent from that list.
Current paid workflows use Team capabilities; Enterprise-only features are not
currently available.

## Choosing Or Changing An Edition

### Move From Community To Team

Team is appropriate when you need event-driven automation or several
people need more precise access control.

Consider Team when you need any of the following:

- non-human API identities for CI/CD runners or external integrations
- stable Service Account run-as identities for Scripts or Backup
  Policies
- custom roles instead of only Admin, Operator, and Viewer
- different permissions for particular resources or teams
- backups triggered by webhooks
- Script event triggers for Workflows, automatic Agent selection or webhook-triggered Scripts
- webhook-triggered builds, deployments, and stack applies
- builds that execute through an external build pool
- custom alert rules beyond Citadel's seeded system rules
- quiet hours, cooldowns, thresholds, required matches, severity changes, or
  resource-specific alert conditions
- continuous drift detection or opt-in automatic updates
- commercial support for a production installation

Resource growth alone is not a reason to upgrade. Community and Team do not
limit the number of platforms or managed resource records.

### Move From Team To Enterprise

Enterprise is not currently generally available. Do not rely on planned identity,
governance, or high-availability features when choosing an edition.

### Move From Team To Community

Returning to Community can make sense when an installation no longer needs
unattended paid workflows, custom access configuration, or commercial support.

Before removing the Team license, review:

- custom roles and resource overrides that remain assigned
- Script event triggers, Script webhooks and automatic Agent selection that will pause
- backup webhooks that will pause and policies that rely on a Service Account
- webhook-triggered builds, deployments, and stack applies that will pause
- queued external build-pool runs that will not start
- custom alert rules that will pause; notification channels and seeded-rule
  delivery remain active
- continuous guardrails and auto-update settings that will pause
- Service Account API tokens and run-as bindings that will be suspended

Citadel retains this configuration and continues enforcing existing custom-role
assignments. Manual operation, recovery, restore, history, and data access
remain available. Reinstalling an eligible Team license reactivates persisted
paid configuration.

### Move From Enterprise To Team

The capabilities included in the replacement license determine which paid
workflows remain available. Review them before replacing the key.

## Editions

### Community

Community includes the core Citadel product:

- all supported platform and connector types
- platforms, stacks, deployments, and builds on existing Local, Agent, and Edge
  Agent platforms
- build-pool definitions and configuration, without build-pool execution
- registries, Git repositories, webhook reception, source synchronization, and
  pending-update detection
- local authentication, MFA, and OIDC login
- users, teams, and the built-in Admin, Operator, and Viewer roles
- backup repositories and backup policy definitions
- on-demand and scheduled backups with a User, and restores
- manual and scheduled Workflows, subject to the requirements of each step
- Script definitions, testing, and manual and scheduled runs on Core or a specific Agent as a User
- built-in alerts, notification channels, and external delivery from seeded
  system rules
- manual drift checks, updates, reconciliation, and rollback
- access to resource history, logs, alerts, and activities

Community has no license-enforced limits on resource counts, schedule counts or schedule frequency.

Technical safeguards such as request-size limits, operation concurrency,
timeouts, and available storage still apply. These protect the installation and
are not edition quotas.

### Team

Team adds capabilities for unattended production operation and advanced
collaboration.

| Capability | What Team Adds |
| --- | --- |
| Custom access control | Custom roles, custom permissions, resource overrides, scoped access grants, Service Accounts, API credentials, and Service Account run-as execution |
| Automated operations | Script event triggers for Workflows, automatic Agent selection, scheduled Citadel updates and webhooks that run scripts, backups, builds, deployments, or stack applies |
| Advanced alerting | Custom alert rules and advanced conditions including quiet hours, cooldowns, thresholds, required matches, severity, and resource scoping |
| Operational guardrails | Continuous drift monitoring, opt-in automatic reconciliation, and resource auto-update safeguards |
| Elastic build execution | Builds dispatched through external build pools that provide dedicated, remote, or ephemeral builder compute |

A Team license can contain a subset of these capabilities. The License page is
the authority for what is included in the installed license.

Subscription scope, duration, support, and renewal are set by the applicable
order or agreement, as explained in the [commercial plan guidance](https://github.com/Citadel-P/Citadel/blob/d42c63cf3a340078ede7530f07ab36d416a0f0f2/COMMERCIAL-LICENSING.md#community-and-team).
Each installation has a different instance-bound license; one license value
cannot be reused across installations.

### Enterprise

Enterprise is reserved for future organizational governance, identity
lifecycle, high availability, and production-assurance capabilities.

Enterprise is not currently generally available. Citadel does not currently
provide SCIM provisioning, a highly available Citadel control plane, immutable
audit delivery, or compliance reporting. These features must not be assumed
from an Enterprise edition label.

An Enterprise license can enable currently shipped Team workflows when their
capabilities are explicitly included. The Enterprise edition name alone does
not enable those workflows or any future Enterprise functionality.

## Features That Are Never Locked

The following operations remain available regardless of license status:

- User sign-in and enforcement of existing permissions
- MFA and existing OIDC login
- reading customer data and configuration
- viewing logs, history, activities, and existing alerts
- creating, testing, and managing notification channels
- routing seeded system alert rules to notification channels
- disabling or deleting resources
- removing custom access assignments
- starting a backup manually or on a schedule with a User
- restoring a backup
- manually rolling back or reconciling a resource
- completing an operation that was already running when the license changed

Citadel does not delete or rewrite configuration when a paid capability becomes
unavailable.

## Open The License Page

An administrator can open:

```text
Administration > License
```

The page shows:

- effective edition
- license status
- licensed edition, when different from the effective edition
- Citadel instance ID
- customer and license identifiers
- activation, expiration, and grace-period dates
- included capabilities
- validation warnings

Expand **License details** to inspect identifiers, the fingerprint, and
issuance information. **Advanced capabilities** shows what the current
edition enables, including during a grace period.

The raw signed license is never displayed after installation.

Only administrators with License permissions can view the license request,
install a license, replace it, or remove it.

## Request A License

An offline license is bound to one Citadel instance.

To request one:

1. Open `Administration > License`.
2. Under **License management**, select **View request** to review the JSON.
3. Select **Copy request**.
4. Send it to the Citadel license issuer through the agreed support or sales
   channel.
5. Receive a signed `.citadel-license` value for that instance.

The request contains:

- product name
- Citadel instance ID
- Citadel Core release version in `MAJOR.MINOR.PATCH` format, such as `1.0.0`
- request generation time

It does not contain credentials, user information, platform addresses, host
identifiers, resource inventory, or resource counts.

## Install Or Replace A License

To install a license:

1. Open `Administration > License`.
2. Under **License management**, select **Install license** or **Replace license**.
3. Paste the complete signed license value and select **Install** or **Replace**.
4. Confirm that the expected edition, customer, dates, and capabilities appear.

Installing a new license replaces the previously installed license atomically.
Citadel verifies both the Ed25519 and ML-DSA-44 signatures locally, then checks
the instance ID, dates, and signed capabilities before storing the license.

Use the complete file from the issuer. A license for another instance, a
modified file, or an older single-signature license will be rejected.

## License Statuses

| Status | Meaning |
| --- | --- |
| Community | No paid license is installed |
| Valid | The paid license is active |
| Grace Period | The license has expired, but paid capabilities remain active until the grace end |
| Not Yet Valid | The license is authentic but its activation time has not arrived |
| Expired | The license and grace period have ended |
| Invalid | The license is malformed, has an invalid signature, or contains invalid data |
| Instance Mismatch | The license belongs to a different Citadel instance |
| Unsupported Schema | This Citadel version cannot read the license format |
| Unknown Signing Key | This Citadel version does not recognize the key used to sign the license |

For `Not Yet Valid`, `Expired`, `Invalid`, `Instance Mismatch`,
`Unsupported Schema`, and `Unknown Signing Key`, Citadel uses Community
capabilities.

## Expiration And Grace Period

Paid capabilities continue normally during the grace period. The License page
shows when the grace period ends.

After the grace period:

- eligible Workflow, Script and backup schedules continue. Paid actions and scheduled Citadel updates pause
- paid webhooks may still be received and authenticated, but they cannot start a
  mutating operation
- queued paid-trigger runs that have not started do not begin
- Scripts configured for Automatic placement cannot start. Citadel keeps the selected executor and run-as identity
- queued external build-pool runs do not lease or provision builder capacity
- external builds already running may finish or be cancelled
- custom alert rules are paused
- notification channels and external delivery from seeded system rules continue
- continuous guardrails and auto-update are paused
- existing custom-role authorization continues to be evaluated
- Service Account credentials and new Service Account run-as work are suspended
  without revoking tokens or changing saved bindings
- administrators can inspect, disable, revoke, and archive retained Service
  Accounts
- paid configuration remains stored and visible
- operations already running are allowed to finish

Affected configuration is shown as `Paused by license`. Citadel does not change
the resource's configured enabled state.

Installing a replacement license reactivates eligible configuration without
requiring every schedule, rule, or resource to be edited.

For Service Accounts, eligible means the account remains enabled and
non-archived and its token is unrevoked and either unexpired or non-expiring.
Citadel does not change token state merely because the capability became
unavailable.

## Removing A License

Under **License management**, select **Remove** and confirm the removal.
Removing the installed license returns Citadel to Community immediately.

The same non-destructive rules used for expiration apply:

- configuration is retained
- paid triggers are paused
- recovery and manual operations remain available
- existing authorization assignments continue to be enforced

Removing a license cannot be used to delete the license file from another
installation or revoke a license remotely. Citadel licensing is offline.

## Moving Or Restoring Citadel

The Citadel instance ID is stored in the Citadel database.

Restoring the complete Citadel database preserves the instance ID, so the
installed license remains bound to the restored instance. Creating a new
database creates a new instance ID and requires a rehosted license.

Do not manually copy an installed license to an unrelated Citadel database. It
will fail instance validation.

## Offline Operation And Privacy

Community needs no vendor-hosted Citadel account, paid activation, or online
license validation. You still set up a local administrator account and sign in
to your own installation. Pulling images and using configured Git repositories,
registries, OIDC providers, or other integrations can require network access.

Citadel does not call a licensing server to validate an installed license.

The license is verified locally using a public signing key embedded in Citadel
Core. The signed license contains safe customer and entitlement metadata, but it
is not encrypted. Protect the license file as administrative configuration and
do not publish it.

Citadel never returns the raw installed license through the API, activity
history, logs, or frontend state.

## Troubleshooting

### The license reports Instance Mismatch

The license was issued for a different Citadel database instance. Copy a new
license request from the current installation and request a rehosted license.

### The license reports Unknown Signing Key

The signing key identified by the license is not in Core's trusted key set.
Release builds trust only the production signing pair. Debug builds also
accept the development pair.
Ask the issuer to verify that the license was issued for your Core build and
provide a license signed with a trusted key.

### The license reports Unsupported Schema

The license uses a format this Core build does not support. Ask the issuer for
a license in a supported format.

### Automated Operations Stopped

Check:

- license status
- grace-period end
- whether `Automated Operations` is included
- whether the individual schedule or webhook is configured and enabled

Check **Instance → Schedules** for blocked Scripts. Review personal triggers
under **Workflows → Config → Triggers**.

### A Webhook Is Accepted But Does Not Execute

Community can receive and authenticate repository webhooks, synchronize source,
and report an available update. Starting a build, deployment, stack apply,
script, or backup from a webhook requires `Automated Operations`.

### A Build Pool Is Ready But Cannot Run A Build

Community can create, inspect, test, update, disable, and delete build-pool
configuration. Executing a build through an external build pool requires
`Elastic Build Execution`. Manual and scheduled Workflow builds on existing Local,
Agent, and Edge Agent platforms remain available.

### A Custom Role Still Applies After Expiration

This is intentional. Citadel continues evaluating existing custom roles so a
license transition cannot unexpectedly change authorization or lock out
administrators.

Administrators can remove assignments, reduce permissions, or delete custom
roles. Creating new custom access configuration requires the corresponding
Team capability.

### A Service Account Token Returns Unauthorized

Check whether the installed license includes **Custom access control** and remains
active or in its grace period. Also verify that the account is enabled and the
token is unrevoked and either unexpired or non-expiring.

Citadel intentionally returns the same Unauthorized response for invalid and
license-suspended machine credentials. An administrator can see the exact
license state from **Administration > License** and inspect retained accounts under
**Administration > Access > Service Accounts**.
