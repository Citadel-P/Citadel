---
title: "Credentials"
description: "Create, reuse, test and rotate Git and registry logins."
---

Open **Configuration → Credentials** to manage logins for [Git Repositories](/resources/git-repositories) and [Container Registries](/resources/registries). Choose a Git repository for source files or a container registry for images. Each resource can use a saved credential.

Search by name, destination, resource type, method or ID. Combine **Tag**, **Resource type** and **Method** filters to narrow the list. On small screens, open **Filters** to see these controls.

## Create and attach a login

1. Select **Add Credential** and give the login a name that describes its purpose, such as `acme-pull` or `acme-publisher`. The optional description supports Markdown.
2. Under **Destination and access**, set **Resource type** to **Git Repository** or **Container Registry**, then choose a **Method**. Enter the destination unless Citadel supplies a fixed host.
3. Enter the login details and select **Save**. You can also select **Create credential** from a Git repository or container registry form. Cancelling that form leaves the saved credential available.
4. Select the credential on each compatible resource. Grant the upstream identity only the rights that resource needs.

| Method | What to provide |
| --- | --- |
| Git access token | HTTPS origin such as `https://git.example.com` and a token |
| Git username and password | HTTP or HTTPS origin and both fields |
| SSH private key | SSH origin including any custom port, username and an unencrypted private key. Configure trusted host keys on Core. |
| Docker Hub | Enter the Docker ID of the account that created the [personal access token (PAT)](https://docs.docker.com/security/for-developers/access-tokens/). Grant read access for pulls and write access for pushes. |
| GitHub Container Registry | Enter the username of the GitHub account that created the [personal access token (classic)](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#authenticating-with-a-personal-access-token-classic). Use `read:packages` for pulls or `write:packages` for pushes. |
| Custom registry | Registry authority, username and password or compatible token |

For example, if `octocat` created the token for `ghcr.io/acme/api`, enter `octocat` as the **Login username** and set the Registry’s **Namespace** to `acme`.

Prefer HTTPS. Explicit HTTP destinations transmit credentials without encryption. Never put secrets in a URL, name, description or tag.

## Access and delegation

Read lets you see safe metadata and the linked resources you can read. A new credential requires global Write. Attaching one requires Write on the target and Read plus Use on the credential. An existing association can appear as **Existing credential** when you cannot inspect it.

Access to a configured resource can allow operations through its saved login. For example, someone authorized to publish through a Build can use the selected Registry's push rights. Review access to publisher Registries independently of Credential permissions.

Admin has both Use and Manage Credentials. Operator can create, edit and use credentials. Viewer can read metadata. Replacing material requires Write and Manage Credentials. Deletion requires Execute and fails while any resource still references the credential.

## Test and rotate

Open a credential and select its name or description in the header to edit it. Save each field separately, or press Escape to cancel. Changing the method or destination requires a new credential.

In **Config**, **Linked resources** lists only the Git repositories and container registries you can read.

A read check requires Read and Use on the credential and Write on the linked resource. Git checks remote references. Docker Hub checks login and GitHub checks package listing. Disabled and custom registries appear in the list without a read check. A successful read does not establish push access. If the login, target or your access changes during the check, reload the page and test again.

Under **Authentication**, review the destination and current revision, then choose **Replace credential material**. Supply the complete new login. Citadel keeps the destination and method fixed. Changing the SSH username requires a new credential. A replacement affects future operations across all linked resources, including resources you cannot see. An operation already dispatched can still use its previous login.

Verify the new login on each intended execution path before revoking the old one. If another user edited the credential, reload and review the current revision before retrying.

Core encrypts login material with the instance encryption key. Preserve that key separately from the database. Saved material cannot be viewed through Citadel. Application Bindings, backup Secrets and service account keys have separate lifecycles.
