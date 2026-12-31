---
title: Dashboards
description: Build a live view of an application or fleet, investigate changes, and choose which dashboard opens by default.
---

Open **Dashboard** for a live view of your resources. On a new instance, the **Overview** dashboard shows which platforms are online, which workloads need attention, and what changed recently. An administrator can edit, rename, or delete this starter dashboard.

Use the dashboard name above the widgets to switch views. Open **Configuration → Dashboards** to browse all the dashboards you can read or create your own.

Use **Collapse resource header** to hide the description and move dashboard actions into **More actions** (•••). The dashboard switcher, tag filters and chart range stay visible.

On phones, the header starts collapsed. Your browser remembers the dashboard setting separately from resource edit pages. On desktop, both share a single setting.

![Production and Storefront tags narrow a dashboard to fleet totals, CPU and memory trends, deployment health, and recent activity](../../../public/screenshots/dashboard.png)
![Production and Storefront tags narrow a dashboard to fleet totals, CPU and memory trends, deployment health, and recent activity](../../../public/screenshots/dashboard-dark.png)

## Create an application dashboard

Suppose you look after a storefront and want to see whether a deployment coincided with a CPU spike. Put its activity and measurements on the same board.

1. Open **Configuration → Dashboards → Create dashboard**. Give it a name such as **Storefront production**. Names must be unique across the instance, even when capitalization differs. You can add a Markdown description.
2. Choose **Application**. Under **Match all tags**, select the tags on your resources, such as **Production** and **Storefront**. Only resources carrying both tags match.
3. Choose **Deployment** as the resource type, then select your storefront deployment under **Target resource**. Both CPU and memory charts will use it. If you skip the target, Citadel creates the dashboard without those charts.
4. Select **Create**. Compare the charts with **Recent activity** and select an event to inspect its details. The charts follow the deployment when a redeploy replaces its container.

For a different starting point, choose **Overview** for fleet health, **Infrastructure and capacity** for platform connectivity and utilization, or **Maintenance** for available updates and completed backups. The Maintenance template also includes **Upcoming schedules** and **Instance updates** for administrators. Choose **Blank** to start with your own widgets.

## Investigate what changed

| When you want to… | Start here |
| --- | --- |
| Find an unhealthy resource | In **Needs attention**, select **Problems**, then a resource. For a failed or degraded workload, the panel shows the recorded diagnostic and observation time when available. For deployments and stacks, edits, renames, and security checks leave the last operation message in place. A successful retry clears it. A resource can also appear under **Updates** if a new image or revision is available. |
| Investigate a security finding | Open **Needs attention → Security**. Select a workload to see its runtime findings by service or why its check could not finish. |
| Find missing checks | Open **Needs attention → Security** and review **Monitoring gaps**. Offline Platforms appear under **Problems**. |
| Check backup protection | Open **Needs attention → Backups** to find policies with run or schedule problems and workloads with unprotected storage. |
| Review an available update | In **Needs attention**, select **Updates**, then a resource. Each image is listed with its stack service, the running and available digests, and when Citadel last checked the registry. For a Git stack, the deployed and latest commits are shown. To go to the resource, use the button at the top of the panel, such as **Open stack**. |
| See which resources make up a count | In **Resource state**, choose a resource type and select a state count. Search the resulting list by name, image, or platform, then open a resource for details. |
| Understand an alert | Select **Open alerts** in **Fleet summary**, review each alert’s severity, then select an alert in the timeline. This also lets you investigate open alerts when **Needs attention** has no matching resource issues. |
| Track specific workloads | In **Watchlist**, pin up to eight platforms, deployments, stacks, or managed Swarm services. Hover over a health icon for its current state or select **View details** for health checks and any recorded operation failure. |
| Compare measurements over time | Use **Chart range** to choose a window from 15 minutes to seven days. Workload memory charts offer **Working set** and **Breakdown** when measurements are available. For a stack, select a service. If it has more than eight service series, open **Full statistics**. |

**Tag Filter** and **Chart range** change the current view. To make either choice the default for everyone who opens the dashboard, change it in **Edit dashboard** and save. Watchlist and chart labels include the hosting platform for workloads when you can view that platform. Widgets update automatically while the dashboard is open.

### Review workload security

The **Security** badge counts resources with policy findings, pending host security updates or monitoring gaps. Each resource counts once, even if it has both a finding and a gap. Select a Platform and choose **Open host updates** to review packages marked **Security**.

Confirmed findings appear first. **Monitoring gaps** lists unavailable Swarm nodes, missing or stale host reports, unknown security counts and pending, outdated or unverified workload checks.

The package count comes from saved checks on online Platforms with current inventory and a successful query and metadata refresh within six hours. Swarm workers also need a connected, compatible Agent with a recent heartbeat. The Platform page checks live node availability, so its count can differ briefly during a disconnect.

Host updates appear even when the alert rule or workload checks are disabled. An open warning can also appear under **Problems**. An expired package report becomes a monitoring gap without resolving any incident.

A Stack with six findings counts once. If it also has an update, it appears in both tabs and counts once in **All**.

For a Deployment with a shared cgroup namespace or missing privilege protection, select **Open security settings** when available. Citadel opens **Config → Advanced → Security**. Save your changes and redeploy. If the Platform enforces a setting automatically, follow the redeploy instruction in the panel.

The widget uses [runtime checks](/resources/platforms/security#check-deployed-workloads). A rejected configuration alone does not add a finding. After applying a fix, wait for the next check or select **Run now** under **Platform → Security** if you have permission.

Platforms with disabled workload checks are excluded from workload coverage. If all matching platforms have workload checks disabled and no host finding is shown, the tab stays visible and shows **Configure security** to users who can manage the policy. A missing, stale or unclassified host report prevents a clean result even if the workload checks passed. When the first host or workload check expires, the widget stops showing **No security findings**. Citadel updates the counts over the dashboard’s realtime connection, including checks outside the preview. If realtime is unavailable, the dashboard checks for updates once a minute.

### Find gaps in monitoring and backups

**All** includes every resource listed in **Problems**, **Security**, **Updates** or **Backups**. Each resource counts once, even when it appears in several tabs. Blue setup reminders appear after other issues and updates.

- **No backup policies** appears for workloads with eligible storage when there are no unarchived backup policies in Citadel. Once you create a policy, uncovered storage appears in **All** as **Unprotected storage**.
- **No host check recorded** means Citadel has no package report or previous successful check for that host. See [Set up host update monitoring](/operations/host-package-updates). A failed check or a missing report after a successful check appears in **All** as **Host checks unavailable**.

**Problems** shows an offline Platform once. If you filter to workloads, **Security** shows which checks the outage affects.

**Backups** lists enabled policies whose latest completed, non-cancelled run failed, timed out, was rejected or interrupted, or finished with warnings. **Backup overdue** means an idle policy is at least one minute past its scheduled time. Citadel uses the policy’s time zone and checks the next occurrence after the later of the policy update and the last scheduled run.

**Unprotected storage** identifies a Deployment, Stack or Swarm Service with at least one eligible mount that lacks a matching policy. A separate policy for the same volume counts as a match. Citadel only lists this issue when it has complete workload inventory and you can read all backup policies. An empty list cannot confirm that every volume has a restorable backup.

### Read a maintenance dashboard

**Upcoming schedules** shows when enabled work is due, how often it repeats, and the time zone for cron schedules when available.

**Recent activity** highlights failures and warnings. Select an event to read its details. **Backup activity** shows completed backups. If the latest run has a problem, select the policy in **Needs attention** to read the recorded error or first warning, then choose **Open backup run** for the full result. [Backup policies and runs](/resources/backups)

**Instance updates** shows the installed and available versions of Citadel Core and PostgreSQL. If a Core check fails, compare the error and last attempt time with the last successful check. If PostgreSQL updates are blocked, look for the reported reason. **View updates** opens the update page. [Upgrade and rollback](/operations/upgrade-and-rollback)

### When a widget looks empty

- **Outside current filter.** The pinned resource is still selected. Clear **Tag Filter** to see it again, or choose tags it carries.
- **Resource unavailable.** Check whether you can open the pinned resource directly. If it was removed, select a new target in **Widget settings**.
- **No measurements in this range.** Widen **Chart range** or open **Full statistics** on the chart. An empty interval has no samples from which to infer zero usage.
- Swarm service charts require a linked Docker service and access to its hosting platform. Check the service’s deployment status if no service is linked. If you lose platform access, the chart hides previous measurements and task counts.
- **Partial live coverage** on a Swarm service means some current tasks have yet to report measurements. Check the latest sample time before comparing it with another service.

Tag filters also affect which events and counts appear.

- **Backup activity** uses the backup policy’s tags. **Recent activity** and **Open alerts** use the owning resource’s current tags, even for older events. Instance-wide events have no tagged owner.
- **Resource state → Containers** shows container counts when the tag filter is clear. For measurements from one container, open its **Stats** tab. [Container statistics](/resources/docker/containers)

## Customize the layout

Choose **Edit dashboard**. Search for **Metric chart** in the **Widget library** and select **+** to add it, or drag it to an open spot on the canvas.

![Dashboard editor with Metric chart in the filtered widget library beside the 12-column canvas](../../../public/screenshots/dashboard-library.png)
![Dashboard editor with Metric chart in the filtered widget library beside the 12-column canvas](../../../public/screenshots/dashboard-library-dark.png)

Select a widget on the canvas to change its settings. The back arrow beside **Widget settings** returns to the library.

- To track another measurement, add **Metric chart**, choose a **Resource type** and **Target resource**, then select CPU, memory, network, or disk I/O. Use **Show legend** to identify series such as network traffic received and sent.
- For an update review, set **Needs attention → Default tab** to **Updates** and choose the resource types you maintain. **Visible rows** sets how many entries appear in the widget.
- To keep recovery instructions close at hand, add **Notes and links** and paste a Markdown link to the runbook.

On a wide screen, drag a widget to the highlighted grid cells or resize it by its corner. You can also choose a size preset or enter its position and size in **Widget settings**. A board can hold 24 widgets, including up to eight metric charts.

Here the CPU chart takes up half the row. Expand **Advanced position & size** to set its width to six columns and place a second chart beside it.

![CPU usage chart selected next to Memory usage with the Platform target and layout settings in the right panel](../../../public/screenshots/dashboard-layout.png)
![CPU usage chart selected next to Memory usage with the Platform target and layout settings in the right panel](../../../public/screenshots/dashboard-layout-dark.png)

**Preview** lets you try the draft. **Save changes** saves the entire layout. If another editor saves first, **Save as private copy** keeps your draft. To start from an existing board, choose **Duplicate** beneath its name.

## Share a dashboard

| Who can read | Who can use it |
| --- | --- |
| **Private** | Only the owner can open or edit it. Signed-in users can create private boards. A personal board stays private. |
| **Everyone in this instance** | An administrator creates the board. Every signed-in user can read it. Team also supports delegated editing. |
| **Restricted** (Team) | Administrators and people with Dashboard access through their user, team, or role can open it. **Read** allows viewing and **Write** allows editing. |

On Team, open the user or team in **Access**, select **Grant Access → Dashboard**, choose the board and permission, then save the override and the form. To change the audience of a shared or restricted board, an administrator can use **Sharing**. Existing grants keep their levels. [Access control](/guides/access-control)

Everyone who can open the board can read its saved notes and links. Widgets respect each viewer’s resource permissions, so two people opening the same board can see different counts or events.

## Choose your default dashboard

Select **Set as home** on a saved dashboard to make it your personal default. Administrators can also choose **Instance default** on a shared or restricted board. Your personal choice takes precedence. If you have no personal choice, **Dashboard** opens the instance default when you can read it. Otherwise, it prompts you to choose a dashboard.

The dashboard list marks your **Current home**. Choose **Reset home** and confirm with **Save my home** to return to the instance default. An administrator who selects **Instance default** instead clears the shared default for people without a personal choice. Opening or duplicating a board leaves your personal default in place.

## Remove a dashboard

Open **Configuration → Dashboards**. Use the row’s **Delete** action and enter the dashboard name to confirm. To remove several boards, select their rows, choose **Delete** in the bottom action bar, and enter `Delete` to confirm.

## See who changed a dashboard

In **History → Activities**, filter by **Dashboard**. Open an edit event to compare configurations, or a creation or deletion event to see the saved configuration at that point. Snapshots omit descriptions, note text, and note links. Events without a snapshot show a summary.

Private dashboard history is visible only to its owner. Shared dashboard history follows the board’s current audience. After deletion, only administrators can see a shared board’s history. To find a change to the instance home, filter by **Instance**.
