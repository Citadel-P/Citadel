---
title: "Share access to Docker applications across teams"
description: "Let support read one application's logs and operations review all Docker hosts. Check what each person can actually see and change in Citadel."
---

A customer reports that checkout failed at 09:14. The person answering
the ticket needs to look up that request in the Storefront logs. Giving
them a login to the Docker host would also put unrelated applications,
including your internal tools, within reach.

In the same Citadel instance, the people planning maintenance need a
different view. They need to see which applications run on each server
but have no reason to read customer requests. Both jobs can be covered
without sharing an administrator account.

```mermaid
flowchart LR
    accTitle: Two ways to share Docker access
    accDescr: Storefront support inherits Read and Logs on a single Stack. Operations inherits a reader Role covering all Platforms, Deployments and Stacks.
    Support[Storefront support] -->|Resource grant| Shop[Storefront Stack]
    Shop --> Logs[Read details and logs]
    Ops[Operations] -->|Role| Reader[Operations reader]
    Reader --> Inventory[Read all Platforms, Deployments and Stacks]
```

**Community** includes Users, Teams and built-in Roles. This arrangement
requires **Team** with **Custom access control** for a new resource grant
and a custom Role.

## Deciding who needs what

The example uses two [Web Editor Stacks](/resources/stacks/web-editor) on Docker Standalone,
`Storefront` and `Internal tools`. The checkout service writes request IDs
to its container logs. An administrator creates individual
[User accounts](/guides/access-control#add-a-teammate) for the people
covering each job. Start with accounts that have no other assignments
and keep the administrator session open for verification.

| Responsibility | Scope | Permission | What stays with the application owner |
| --- | --- | --- | --- |
| Storefront support | Only `Storefront` | Stack **Read** and **Logs** | Editing, deploying, terminal access and Bindings |
| Operations inventory | All Platforms, Deployments and Stacks | **Read** on those three types | Logs, changes and lifecycle actions |

The difference matters when you add a third Stack. Operations should see
it as soon as it exists. Support should gain access only if someone
explicitly adds it to their responsibilities.

## Giving support access to Storefront

Under **Access → Teams**, create an enabled Team named `Storefront support`.
Select the support accounts under **Users** and leave **Roles** empty.
Even a read-only Role can expose other applications.

1. Open **Advanced → Overrides → Grant Access** and select **Stack**.
2. On `Storefront`, set the level to **Read** and add **Logs**. Leave
   **Terminal** and **Resource Bindings** unselected.
3. Leave `Internal tools` at **None**. Save the dialog and then the Team.

![The Storefront support Team has Read and Logs on Storefront and no grant on Internal tools](../../../public/screenshots/team-stack-logs.png)
![The Storefront support Team has Read and Logs on Storefront and no grant on Internal tools](../../../public/screenshots/team-stack-logs-dark.png)

A support member can now open **Storefront → Services → Logs**, choose
the checkout container and look for the request around 09:14. Check the
time zone and available log history. A request ID, timestamp and service
name are usually enough for a useful handoff to the owner.

**Read** also exposes Stack details. Review the configuration and the
application's logging practices before sharing access. For a Git Stack,
[repository browsing](/resources/stacks/git#inspecting-deployed-source) requires separate
Git Repository Read access. Anyone with log access can also see any
passwords the application writes to its logs.

## Giving operations an inventory

Under **Access → Roles**, create `Operations reader`. In the **Permissions
Matrix**, select **Read** for Platforms, Deployments and Stacks. Leave
other types at **None** and additional capabilities unselected.

![Operations reader with Read on Platforms, Deployments and Stacks and no grant on Swarm Services](../../../public/screenshots/role-permissions.png)

Save the Role. Under **Access → Teams**, create an enabled `Operations`
Team, assign that Role and select the operations users. Save the Team.
The next maintenance review can include both Stacks without exposing
either application's logs through this Role.

## Checking the two views

Use a separate browser session for each account. Generate a harmless
test request and have the owner confirm its request ID appears in the
checkout logs. Then check that support can find the same ID. Copy the address of
`Internal tools` from the administrator session to check access directly.

| Check | Support member | Operations member |
| --- | --- | --- |
| Open `Storefront` | Can read details | Can read details |
| Find the request in its logs | Can read logs | Logs unavailable |
| Open `Internal tools` by URL | Denied or resource not found | Can read details |
| Open a terminal or use Bindings on Storefront | Unavailable or denied | Unavailable or denied |
| Edit or redeploy either Stack | Unavailable or denied | Unavailable or denied |

If support can see `Internal tools`, inspect the account's own Roles,
direct grants and **all** enabled Teams it belongs to. Grants add up.
**None** contributes no permission and cannot cancel another grant.
Someone covering both jobs would see the inventory plus logs for Storefront.

## When responsibilities change

For a new support shift, change membership in `Storefront support`.
When a person leaves that duty, remove them from the Team and repeat
the log and direct-link checks. Review the account's remaining assignments
and the access changes in **Activities**.

Keep release authority separate. A Stack deployment needs **Execute**
and **Apply**. Execute also allows lifecycle actions including deletion.
Review the [permission matrix](/reference/permissions) before extending
the role of someone who only needs to investigate requests. For automation,
use a dedicated [Service Account](/guides/service-accounts) so a deployment
doesn't depend on who happens to be covering support.
