# Community packaging review

## Backup schedules · 24 December 2026

Community includes Backup Policy schedules. A user who can restore a snapshot also needs a reliable way
to take new ones while away. This removes one incentive to buy Team.
There is no customer conversion data here to quantify the trade-off.

The API, form, scheduler, worker and coverage indicators allow cron and time
zone selection without Automated Operations. Test a scheduled run with a
User, duplicate occurrence handling and denial of unlicensed webhooks.
Scheduled Scripts and webhook-triggered backups still require Automated
Operations. Service Accounts still require Custom access control.

No change to ELv2, signed keys or stored policies is needed. Publish the
[Community notice](content/docs/overview/community-commitment.md) before
release.

## Git-triggered deployment proposal

This is not an approved entitlement change.
Do not advertise proposed free features before they are implemented and released.

| Candidate | Current behavior | Proposed question |
| --- | --- | --- |
| Basic Git-triggered deployment | Webhook reception and source synchronization are Community; mutating deployment/apply requires Team | Would one straightforward Git webhook deployment remove a major adoption obstacle without eliminating the value teams buy? |

Interview individual self-hosters and prospective paying teams separately.
Record installation/workflow completion, upgrade objections, and reasons to pay
or renew. Do not use GitHub stars or a single discussion thread as revenue or
adoption forecasts. Do not collect installation telemetry without an explicit
privacy decision and appropriate user consent.

## Before changing the paid boundary

Record the chosen scope, affected capabilities, evidence and trade-offs in a
separate reviewed decision. Identify both backend and frontend enforcement,
scheduler/webhook dispatch, upgrade/downgrade behavior and regression coverage.
Preserve existing authorization and non-destructive recovery. Do not introduce
licensing-driven architectural abstractions merely to rearrange the free tier.

Only then implement the change and align the version-specific edition matrix,
UI, website and release notes. Newly released Community functionality joins
the protected minimum; it must not later be reclaimed as paid-only.

There is no promised delivery date, revised price or free-feature announcement
for the Git proposal. Current signed product keys continue to control Team access.
