---
title: "Profile and sessions"
description: "Update your profile, change your password, and review browser sessions."
---

Open **Profile** from your account menu to manage your own account. You do not
need administrator access. Administrators manage other accounts through
[Access control](/guides/access-control).

## Update your profile

The **Account** card shows your sign-in method, account creation date, direct
roles, and teams. Select the pencil beside your name, enter a unique display
name, and select **Save**. Email is read-only. The operator manages the name
and sign-in settings for shared accounts.

Under **Preferences**, changes to the time zone, clock format, date display,
and appearance save automatically. A green check and **Saved** appear beside the
control for three seconds after a successful save. Your time settings
affect profile and session timestamps. Each scheduled job keeps its own
schedule and time zone.

The default corner radius is **Small**. Choose **None** under **Customize
appearance** for square corners. Saved radius preferences carry forward on
upgrade.

**Date display** defaults to **Relative**, such as “2 days ago”. Choose
**Exact** to show full dates and times throughout Citadel, including tables,
activity sheets, resource details, and profile sections. Hover over a date
to see its exact timestamp. Exact timestamps use your selected time zone and clock format;
log timestamps and scheduled execution times remain precise.

## Instance settings

Administrators manage installation-wide controls through
[Instance settings](/operations/instance-settings). Release checks and update
schedules are under **Administration → Updates → Config**; see
[upgrade and rollback](/operations/upgrade-and-rollback).

These controls are separate from personal preferences.

## Change your password

For a local account, open **Security → Password** and select **Change Password**.
In the dialog, enter the current password, new password, and confirmation, then
submit the change. Select **Cancel** to close the dialog and clear the fields.
Follow the length requirement shown in the form. Other Citadel refresh sessions are revoked;
the current session is retained when Citadel can identify it.

For an account whose password is managed by an identity provider, change it
there. Citadel does not provide a local password-change form for that account.
See [OIDC providers](/guides/oidc-providers).

Under **Security → Two-factor authentication**, select **Manage two-factor
authentication** to enroll an authenticator or manage recovery codes in a dialog.
The badge beside the heading shows whether MFA is enabled or disabled. It shows
**Unavailable** if the status cannot be read or the account cannot use local-password MFA.
If the status cannot be loaded, the management dialog offers **Retry**.
Follow the [two-factor guide](/guides/two-factor-authentication)
before replacing or losing access to a device.

## Review active sessions

Under **Security → Active sessions**, expand **Manage active sessions** to review
the browser/device description,
IP address, last-seen time, and expiration. **Current** identifies this browser
session. Shared networks or proxies can make several sessions show the same IP.
Select **Refresh** to check for new sessions.

- Select **Revoke** for a session you no longer use and confirm.
- Select **Sign Out Others** to revoke other active sessions while retaining
  the current one.
- Use the account menu's sign-out action to leave the current session.

Revoking a session signs that browser out of Citadel. It does not sign you out
of an upstream OIDC provider; manage that provider's sessions separately.

**Sign Out Others** is disabled when there are no other sessions to revoke.
If other sessions are listed but the action is unavailable, sign in again so
Citadel can identify the current refresh session. If you cannot sign in at all, use an MFA recovery code
when applicable or contact another administrator. Restarting Core does not reset
your password or reopen first-run setup.
