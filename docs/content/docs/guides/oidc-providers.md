---
title: "OIDC providers"
description: "Configure OpenID Connect providers for Citadel sign-in."
---

OIDC providers let users sign in to Citadel with an external identity provider such as Keycloak, Auth0, Entra ID, Google Workspace, or another OpenID Connect provider.

Citadel uses the provider only to verify who the user is. After login, Citadel still manages:

- sessions
- roles
- teams
- resource access
- permissions
- audit and activity history

Local Citadel login remains available, including the local admin account.

## Set up company sign-in

OIDC connects Citadel to your identity provider. Your organization's sign-in
administrator should supply the client settings and configure the callback.

1. Open **Administration → OIDC Providers** and add a provider.
2. Enter the issuer URL and client settings supplied by the sign-in administrator.
3. Register the callback URL shown by Citadel with that provider.
4. Test discovery, save the settings, and test sign-in with an approved account.
5. Confirm the new account has the intended Citadel access.

Keep a working local administrator account while testing. Signing in through a
provider does not by itself grant access to every resource. The sections below
explain discovery, claims, and account assignment.

## When To Use OIDC

Use OIDC when your organization already manages users in a central identity provider and you want users to sign in with that account.

Good examples:

- company SSO through Entra ID
- self-hosted SSO through Keycloak
- workspace login through Google Workspace
- customer or team login through Auth0

Do not use OIDC as a replacement for Citadel permissions. The provider confirms identity; Citadel still decides what the user can see or change.

## Before You Start

Create an application/client in your OIDC provider.

Use Authorization Code Flow with PKCE.

Configure the redirect URI shown by Citadel on the provider form. It will look like:

```text
https://citadel.example.com/api/v1/authentication/oidc/<provider-id>/callback
```

The redirect URI must match exactly in the provider.

Recommended provider settings:

- Flow: Authorization Code
- PKCE: enabled
- Scopes: `openid profile email`
- ID token: enabled
- Refresh tokens: not required for Citadel

Citadel does not store provider access tokens or provider refresh tokens.

## Create A Provider

Open:

```text
Administration -> OIDC Providers
```

Create a provider with:

- `Display name`: button label shown on the login page, such as `Company SSO`
- `Name`: stable internal name, such as `company-sso`
- `Issuer URL`: provider issuer, such as `https://sso.example.com/realms/company`
- `Client ID`: client/application id from the provider
- `Client secret`: client secret, when the provider requires one
- `Scopes`: usually `openid profile email`
- `Enabled`: whether users can see and use this provider on the login page

![Company SSO provider with its issuer URL, Test button, Citadel client ID and a saved client secret](../../../public/screenshots/oidc-provider.png)
![Company SSO provider with its issuer URL, Test button, Citadel client ID and a saved client secret](../../../public/screenshots/oidc-provider-dark.png)

Select **Test** beside **Issuer** before enabling the provider. It fetches issuer metadata
and checks the required authorization, token, and JWKS endpoints. It does not
validate the client ID/secret, callback registration, or claim policy. After
saving, complete a real sign-in with an approved non-admin account; repeat this
after client-secret rotation.

Client secrets are encrypted at rest and are never shown again after saving.

The issuer URL must be reachable from the Citadel server, and the authorization URL returned by discovery must be reachable from users' browsers.

## Login Buttons

Enabled providers appear on the Citadel login page as buttons:

```text
Continue with Company SSO
Continue with Keycloak
```

When a user clicks a provider:

1. Citadel redirects them to the provider.
2. The provider authenticates the user.
3. The provider redirects back to Citadel.
4. Citadel validates the provider response and resolves the local account.
5. If the account is eligible, Citadel creates its normal session.
6. The user lands in the Citadel app.

The local username/password form remains available.

## User Matching

After the provider's sign-in checks pass, Citadel looks up the provider
and its stable subject claim together. This pair identifies the account
even when the email changes.

```mermaid
flowchart LR
    accTitle: How Citadel chooses an account for an OIDC login
    accDescr: Citadel first looks for a provider and subject link. Otherwise it checks for an eligible email link, then for permission to create a new account. If none applies, sign-in fails.
    Known{Already linked?} -->|Yes| User[Existing user]
    Known -->|No| Match{Can link email?}
    Match -->|Yes| User
    Match -->|No| Create{Can provision?}
    Create -->|Yes| New[New user]
    Create -->|No| Stop[Sign-in denied]
```

An existing link requires an enabled Citadel user. For a new identity,
Citadel can [link by email](#email-auto-link) only when auto-linking is
on and a verified email matches exactly one account. Creating a user
requires [auto-provisioning](#auto-provision-users) and an unused email.
An ambiguous match or a disabled account blocks sign-in. Only a newly
created account receives the [default Role](#default-role).

## Auto-Provision Users

Auto-provisioning lets Citadel create a local user the first time an approved OIDC user signs in.

When disabled, unknown OIDC users are rejected unless email auto-linking is enabled and succeeds.

The `Default Role` picker only applies when auto-provisioning is enabled. When auto-provisioning is off, Citadel does not create new users, so there is no new user to receive that role.

Use auto-provisioning when your identity provider is already trusted to control who can access Citadel.

Recommended safe setup:

- Enable `Require verified email`
- Configure `Allowed email domains`
- Configure a `Required claim` when your provider supports groups or roles
- Assign a low-privilege default role, such as Viewer

Do not auto-provision users directly as admins.

## Email Auto-Link

Email auto-link connects a new OIDC identity to an existing Citadel user when the email address matches.

This is useful when users already exist in Citadel and you are migrating them to SSO.

For safety:

- Email auto-link is disabled by default.
- Only enable it intentionally.
- Keep `Require verified email` enabled.
- Citadel should only link when the matching local email is unique.

Never auto-link users by unverified email.

## Verified Email

When `Require verified email` is enabled, Citadel requires the provider to send:

```text
email_verified = true
```

This is checked on every new OIDC login, including previously linked accounts,
before identity resolution.

Keep this enabled unless your provider does not support the claim and you have another strong gate, such as a required group claim.

## Allowed Email Domains

Allowed domains are checked on every new OIDC login, including previously linked
accounts, as well as provisioning/linking.

Example:

```text
company.com
engineering.company.com
```

With this setting, a user with `alice@company.com` can pass the domain gate. A user with `alice@gmail.com` cannot.

Use domains as a broad safety check. For tighter control, also use a required claim.

## Required Claims

Under **Claims**, set **Required Claim Name** to `groups` and **Required Claim Values**
to `citadel-users`. With **Allowed Email Domains** set to `example.com`, the user
must meet both conditions. This check restricts sign-in. It does not assign a Citadel role.

![Claims settings requiring an example.com email address and membership in the citadel-users group](../../../public/screenshots/oidc-claims.png)
![Claims settings requiring an example.com email address and membership in the citadel-users group](../../../public/screenshots/oidc-claims-dark.png)

For Keycloak, configure a protocol mapper to emit a **top-level** string or
string-array claim in the **ID token**, for example:

```json
{ "roles": ["citadel-users"] }
```

Set **Required Claim Name** to `roles` and **Required Claim Values** to `citadel-users`.
Citadel performs exact top-level claim-name lookup; it does not traverse nested
objects such as `realm_access.roles` or `resource_access.<client-id>.roles`.
A literal top-level key containing dots is a different claim, not a nested path.
Nested objects are ignored; there is no UserInfo fallback.

Required claims, verified-email, and allowed-domain gates apply on every new
OIDC login, even for linked accounts. Changing these gates can reject future
logins but does not immediately revoke already-issued Citadel sessions.

For Entra ID, common claim names include:

```text
groups
roles
```

Provider claim formats vary. Use your provider's token preview/debug tools to confirm the exact claim name and value.

## Default Role

The default role is assigned when Citadel auto-provisions a new user.

Use a low-privilege role first, such as:

```text
Viewer
```

After the user exists, an admin can assign more roles, teams, or resource-specific access from the Access page.

The default role does not automatically update existing users every time they log in.

## Teams And Roles

Citadel manages role and team membership after OIDC sign-in.

Admins manage access in:

```text
Administration -> Access
```

OIDC claims can restrict sign-in, but they do not automatically map users to
Citadel Roles or Teams. Manage those assignments from **Administration → Access**.

## Disable A Provider

Disabling a provider hides it from the login page and prevents new logins through that provider.

Existing Citadel sessions are not automatically revoked when a provider is disabled. Users with active Citadel sessions may remain signed in until their Citadel session expires or they log out.

Use disable when:

- testing provider configuration
- temporarily blocking SSO login
- replacing a provider

Use delete only when the provider and its linked identities should be removed from Citadel.

## Delete A Provider

Deleting a provider removes its configuration and external identity links.

Local Citadel users are not deleted.

After deletion, users can no longer sign in through that provider unless it is recreated and their identities are linked again.

Prefer disabling first if you are not sure.

## Rotate A Client Secret

Rotate the client secret in both places:

1. Create or rotate the secret in the OIDC provider.
2. Update the client secret in Citadel.
3. Save the provider.
4. Run `Test discovery`.
5. Test login with a non-admin account.

Citadel does not show the existing secret. Leaving the secret field empty when editing should keep the current secret.

## Troubleshooting

### Provider Does Not Appear On Login Page

Check:

- provider is enabled
- discovery test succeeds
- Citadel frontend can reach the backend
- you refreshed the login page

### Redirect URI Mismatch

The provider usually shows an error if the redirect URI does not match.

Copy the redirect URI from Citadel and paste it exactly into the provider. Watch for:

- `http` vs `https`
- trailing slashes
- wrong hostname
- missing `/api/v1`
- wrong provider id

### Login Rejected After Provider Authentication

Check:

- auto-provisioning is enabled, or the identity is already linked
- email is present when needed
- `email_verified` is true when required
- email domain is allowed
- required claim exists and contains the configured value
- the local Citadel user is enabled

### User Signs In But Has No Access

OIDC login does not grant full access by itself.

Assign access in:

```text
Administration -> Access
```

Add the user to teams or assign roles/resource access directly.

### Test Discovery Fails

Check:

- issuer URL is correct
- issuer URL is reachable from the Citadel server
- provider exposes `/.well-known/openid-configuration`
- TLS certificate is valid
- provider authorization, token, and JWKS endpoints are present

Do not enter the authorization endpoint or token endpoint as the issuer URL. Enter the issuer base URL.

## Security Notes

- Keep local admin login available as break-glass access.
- Do not assign admin access automatically from OIDC.
- Keep client secrets out of screenshots, logs, and tickets.
- Use verified email and required claims for auto-provisioning.
- Disable providers that are no longer trusted.
- Use HTTPS for Citadel and the OIDC provider.

Complete OIDC sign-in in the browser that started it, with cookies enabled. If
the callback fails, start sign-in again from Citadel.
