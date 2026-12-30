---
title: "Use Infisical secrets in a Deployment"
description: "Connect an Infisical machine identity, bind a shared secret to a container, and verify rotation and failed redeployments."
---

Give an Nginx container a test value from Infisical without pasting that value
into Citadel's Deployment configuration. You'll verify the value in the running
container, rotate it, and see what happens if Citadel can't read it.

The **credential** identifies the Infisical project and environment. The
**binding** maps a folder and key to a name the Deployment can use. You can
also use Infisical with [Stacks](/resources/stacks) and
[Swarm Services](/resources/swarm-services).

## Before you start

- Use a test project in Infisical and an [online Docker Standalone Platform](/getting-started/first-platform).
  Citadel Core needs HTTPS access to Infisical.
- Use a Citadel account with permission to deploy a container and open its terminal.
  To create and test the login, you need global Credential Write and Manage Credentials.
  To add a new provider key, you need Read and Use on the credential, Write on
  the Deployment and global Binding Write. See [credential permissions](/resources/credentials#access-and-delegation).
- Use only the sample values below. Users with container inspection or terminal
  access can read environment variables.

## 1. Prepare Infisical

1. Open your test project. Copy its **Project ID** from the project settings
   and check the environment slug. This example uses `dev` for Development.
2. In that environment, create a **shared** secret in the root folder (`/`).
   Name it `CITADEL_TEST_SECRET` and set its value to `hello-from-infisical-v1`.
   Create it directly in this folder. Citadel excludes imported secrets.
3. In the organization, open **Access Control → Machine Identities**. Create a
   machine identity named `citadel-test` and configure **Universal Auth**.
   Select **Add Client Secret** and save the client ID and client secret securely.
4. In the **project**, open **Access Control → Machine Identities → Add Machine
   Identity to Project**. Choose **Assign Existing**, select `citadel-test` and
   grant it read access to the test secret's value.

See Infisical's [illustrated Universal Auth guide](https://infisical.com/docs/documentation/platform/identities/universal-auth)
for the identity and project access screens.

## 2. Connect Citadel to Infisical

Open **Configuration → Credentials → Add Credential**. Name the credential
`infisical-test`, then fill in **Destination and access** and **Login**.

| Field | Value |
| --- | --- |
| Resource type | **Secret Provider** |
| Method | **Infisical** |
| Destination | `https://app.infisical.com`, `https://eu.infisical.com`, or your self-hosted HTTPS base URL. Omit the `/api` suffix. |
| Project ID | The ID of your test project |
| Environment slug | `dev` or the slug you checked in step 1 |
| Client ID and Client secret | The machine identity's Universal Auth credentials |

![Infisical credential with the project ID, dev environment and masked Universal Auth fields](../../../public/screenshots/infisical-login.png)
![Infisical credential with the project ID, dev environment and masked Universal Auth fields](../../../public/screenshots/infisical-login-dark.png)

Select **Test connection**, then **Create Credential**. Expand the saved
credential header to check the destination, project ID and environment.

![Saved Infisical credential showing the destination, project ID and environment in the header](../../../public/screenshots/infisical-credential.png)
![Saved Infisical credential showing the destination, project ID and environment in the header](../../../public/screenshots/infisical-credential-dark.png)

> **Test connection** checks the machine identity's login. It can succeed with
> the wrong project ID or environment slug. **Test access** on the binding
> checks whether that identity can read the specific secret.

## 3. Bind the secret to a Deployment

1. Open **Deployments → Add Deployment**. Select your test Platform and name
   the Deployment `infisical-test`.
2. Choose **External** under **Image Source**, select **Docker Hub**, enter
   `nginx:alpine` and select the `bridge` network. Leave **Ports** empty.
3. Select **Create Deployment**. You can add the binding before the first deploy.
4. Open the Deployment's **Bindings** tab and select **Add Binding → Secret**.

| Field | Value |
| --- | --- |
| Source | **Infisical · infisical-test** |
| Folder | `/` |
| Secret key | `CITADEL_TEST_SECRET` (case-sensitive) |
| Binding name | Change the suggestion to `MY_SECRET` |

![Deployment binding mapping MY_SECRET to CITADEL_TEST_SECRET in the Infisical root folder](../../../public/screenshots/infisical-binding.png)
![Deployment binding mapping MY_SECRET to CITADEL_TEST_SECRET in the Infisical root folder](../../../public/screenshots/infisical-binding-dark.png)

Select **Test access**. Citadel reads the key without displaying its value.
Once the check succeeds, select **Add secret**.

## 4. Deploy and verify

Under **Config → Environment**, add this line. The left side names the container
variable. The placeholder on the right refers to the Citadel binding.

```dotenv
MY_SECRET=${MY_SECRET}
```

![Environment editor recognizing the MY_SECRET binding in the container variable assignment](../../../public/screenshots/infisical-environment.png)
![Environment editor recognizing the MY_SECRET binding in the container variable assignment](../../../public/screenshots/infisical-environment-dark.png)

Check that **Variable references** lists `MY_SECRET` as a **Secret**.
Select **Save Changes**, then **Deploy** and confirm the operation. If the
container is already running, select **Redeploy**.

Open **Container**, select **Terminal** from **Container view**, choose **sh**
and select **Connect**. Run this check with the sample value.

```sh
[ "$MY_SECRET" = "hello-from-infisical-v1" ] && echo PASS || echo FAIL
```

You should see `PASS`. Select **Disconnect**. For a real credential, verify that
the application can authenticate without entering the credential in a terminal.

## 5. Rotate the test value

1. In Infisical, change `CITADEL_TEST_SECRET` to `hello-from-infisical-v2`.
   The running container still has the first value. Changing a remote secret
   triggers neither a redeployment nor a pending-change reminder in Citadel.
2. Select **Redeploy** in Citadel. A restart reuses the existing container
   and its environment.
3. Connect to the replacement container's terminal and check the new value.

```sh
[ "$MY_SECRET" = "hello-from-infisical-v2" ] && echo PASS || echo FAIL
```

A second `PASS` confirms that Citadel fetched the changed value during redeployment.

## Why a failed redeployment can leave a healthy container

Citadel reads referenced secrets before removing the existing container.
If Infisical can't return a required secret, Citadel stops the operation at
that step. The previous container can stay **Healthy** with its original
environment while **Activities** records a failed deployment attempt.

![Previous deployment attempt failed warning while the existing container is healthy](../../../public/screenshots/infisical-failure.png)
![Previous deployment attempt failed warning while the existing container is healthy](../../../public/screenshots/infisical-failure-dark.png)

To reproduce this on the disposable Deployment, delete **only the test key**
in Infisical and select **Redeploy**. Check **Activities** for the failure.
The `v2` check should still pass in the original container. Restore the key,
test access again and redeploy to recover.

Deleting a key from Infisical leaves any previously injected value in the
running container. To invalidate a real token, revoke it at the service that
issued it.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| **Test connection** fails | Verify the Infisical region, base URL, client ID and client secret. Check that Core trusts the endpoint's TLS certificate. |
| Login succeeds but **Test access** fails | Check project membership, permission to read values, environment slug, absolute folder and exact key. If the saved project or environment is wrong, create a credential with the correct scope and select it in the binding. |
| The terminal check prints `FAIL` | Check the binding name and the placeholder in **Environment**. Confirm that the last deployment succeeded and reconnect to the current container. |

## Clean up

Delete the test Deployment. Citadel removes its inline secret definition when
the last binding and consumer grant are gone. Check **Linked resources** before
deleting the test credential. In Infisical, remove the test key and revoke the
test identity's client secret.
