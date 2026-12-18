---
title: "Credentials"
description: "Create, reuse, test and rotate Git and registry logins."
---

Open **Configuration → Credentials** to manage logins for [Git repositories](/resources/git-repositories) and [Registries](/resources/registries). Stacks, Deployments, Services and Builds continue to select those resources.

## Create and attach a login

1. Select **Create Credential** and choose **Git** or **Registry**.
2. Choose a method and destination, then give the login a name that describes its purpose, such as `acme-pull` or `acme-publisher`.
3. Supply the login material and save. You can also create the credential from a Repository or Registry form. Cancelling that form leaves the saved credential available.
4. Select the credential on each compatible resource. Grant the upstream identity only the rights that resource needs.

| Method | What to provide |
| --- | --- |
| Git access token | HTTPS origin such as `https://git.example.com` and a token |
| Git username and password | HTTP or HTTPS origin and both fields |
| SSH private key | SSH origin including any custom port, username and an unencrypted private key. Configure trusted host keys on Core. |
| Docker Hub | Login username and personal access token for `docker.io` |
| GitHub Container Registry | Login username and personal access token for `ghcr.io`. Set the package owner on the Registry. |
| Custom registry | Registry authority, username and password or compatible token |

Prefer HTTPS. Explicit HTTP destinations transmit credentials without encryption. Never put secrets in a URL, name, description or tag.

## Access and delegation

Read lets you see safe metadata and the linked resources you can read. A new credential requires global Write. Attaching one requires Write on the target and Read plus Use on the credential. An existing association can appear as **Existing credential** when you cannot inspect it.

Access to a configured resource can allow operations through its saved login. For example, someone authorized to publish through a Build can use the selected Registry's push rights. Review access to publisher Registries independently of Credential permissions.

Admin has both Use and Manage Credentials. Operator can create, edit and use credentials. Viewer can read metadata. Replacing material requires Write and Manage Credentials. Deletion requires Execute and fails while any resource still references the credential.

## Test and rotate

Open **Usage** to see directly linked resources visible to you. A read check requires Read and Use on the credential and Write on the linked resource. Git checks remote references. Docker Hub checks login and GitHub checks package listing. Disabled and custom registries remain visible in Usage but have no read check. A successful read does not establish push access. If the login, target or your access changes during the check, reload the page and test again.

Choose **Replace credential material** from Overview. Supply the complete new login. Citadel keeps the destination and method fixed. Changing the SSH username requires a new credential. A replacement affects future operations across all linked resources, including resources you cannot see. An operation already dispatched can still use its previous login.

Verify the new login on each intended execution path before revoking the old one. If another user edited the credential, reload and review the current revision before retrying.

Core encrypts login material with the instance encryption key. Preserve that key separately from the database. Saved material cannot be viewed through Citadel. Application Bindings, backup Secrets and service account keys have separate lifecycles.
