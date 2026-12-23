---
title: "Container Registries"
description: "Configure image registries used by Deployments, Stacks, Services, and Builds."
---

Registries let Citadel pull container images, check image updates, and push images created by builds.

If you host your own registry, see how to [rehearse a registry restore on a separate server](/use-cases/registry-recovery)
and verify a pull from a clean host.

Use registries when:

- a deployment pulls an external image
- a web editor stack checks service images for updates
- a build pushes a generated image
- you want to pull an image onto a platform from Citadel
- private registry credentials are required

## Use public or private images

For a public Docker Hub image, select the built-in **Docker Hub** registry in
the application form. You do not need to add credentials.

For a private image, open **Providers → Container Registries** and select **Add Container Registry**. Enter the provider, name, optional description, tags and status. Configure the destination. Under **Authentication**, select a compatible [credential](/resources/credentials) or choose **Create credential**. Save the Registry and select it in the application or Build Project.

For GitHub and Custom registries that allow public access, choose **Use anonymous access** in the selector. To review a linked login, choose **View credential**. It opens in a new tab if you have read access. Credentials created here remain saved even if you cancel the registry form.

## Supported providers

| Provider | Destination | Authentication |
| --- | --- | --- |
| Docker Hub | `docker.io` and an image namespace | A separate private entry requires a Docker Hub login. Use the built-in entry for public images. |
| GitHub | `ghcr.io`, a namespace and its owner type | Choose User or Organization for the package owner. The login may belong to a separate bot. Public access can be anonymous. |
| Custom | Host with optional port, plus an optional repository prefix | Choose anonymous access or a username and password or compatible token. |

Citadel checks authenticated Docker Hub and GitHub connections on attachment. A Custom login is checked when used. Test a pull on the intended Platform and a push from the intended builder before relying on those permissions.

## Registry Status

Registry status controls how the registry is presented for use.

- `Active`: available for normal selection and use.
- `Deprecated`: still available, but shown with a warning.
- `Disabled`: hidden from selection and cannot be used for new configuration.

Use `Deprecated` when you are migrating workloads away from a registry but existing resources still depend on it. Use `Disabled` when the registry should no longer be selected.

## Default Registry

Citadel includes a default registry entry. The default registry cannot be edited or deleted.

Use the default registry for public images that do not require credentials. Create a separate registry when you need private credentials, provider-specific package discovery, or clearer ownership in deployment and stack configuration.

## Image destinations

Enter a Custom address such as `registry.example.com:5000` without a scheme, path or login. For a single host name such as `registry`, include its port, for example `registry:443`. Docker can interpret a bare name as a Docker Hub namespace. The name `localhost` works without a port. Use the same host and port on the credential and the Registry.

Put a path like `team/platform` in the namespace field. Image paths must match whole namespace segments. For example, `team/platform/api` is inside that prefix and `team/platform-tools/api` is outside it.

Changing the host, namespace or package owner of an authenticated Registry requires selecting authentication again. A disabled or reassigned destination can interrupt pending work.

For a Stack, Citadel checks rendered service images on the executing host after pre-deploy commands and interpolation. A namespace-restricted Registry requires prebuilt images. Docker CLI credentials apply to a host. Limit the upstream account to the intended repositories and actions.

## Using Registries In Deployments

For a deployment with image source `External`, select a registry and enter an image reference.

During deploy, Citadel:

1. pulls the image from the selected registry
2. resolves the local Docker image id
3. injects deployment variables and secrets
4. creates or recreates the container

Auto update for deployments also depends on the selected registry. It checks the configured external image tag for a new digest.

For deployment setup, see [Deployments](/resources/deployments).

## Using Registries In Web Editor Stacks

Select a **Container Registry** when creating a Web Editor Stack. Citadel uses its credentials
for deployment and service-image update checks on Docker Standalone and Swarm.
The selected Platform determines whether deployment uses Docker Compose or a
native Swarm Stack. The Compose definition or Build Images bindings determine
the images used by its services.

For web editor stack setup, see [Web Editor Stacks](/resources/stacks/web-editor).

## Using Registries In Builds

Builds use registries as image push targets.

In a build project, select:

- Registry: the registry that owns the image repository.
- Image repository: repository path under that registry, without the host or tag.
- Tags: one or more tag templates.

Example with GitHub Container Registry:

```text
Registry: ghcr.io
Image repository: acme/platform/api
Tags: {branch}-{shortSha}, latest
```

Citadel resolves the final image references during the build run:

```text
ghcr.io/acme/platform/api:main-a4c8e3c1d420
ghcr.io/acme/platform/api:latest
```

Private image pulls need read access. Publishing Build output also needs push
access to the destination repository.

For build setup, see [Builds](/resources/builds).

## Pulling Images To A Platform

Registries are also used when pulling an image into a platform from the Images page.

Select:

- the target platform
- the registry
- the image reference

Citadel uses the registry credentials to pull the image onto the selected Docker host. After that, the image can be selected as a local deployment image.

## Credentials And Secrets

The Registry stores a reference to a [credential](/resources/credentials). Its provider settings contain no login material.

Grant each login only the access it needs.

- For Docker Hub, use a personal access token (PAT) with read or write access to the required repositories.
- For GitHub Container Registry, use a personal access token (classic) with `read:packages` for pulls or `write:packages` for pushes.
- For a custom registry, use read-only credentials for pulls and grant write access to builds that push images.

To rotate a token, issue a replacement at the provider, choose **Replace credential material** on the credential, and save. Verify a pull on an intended Platform, or a Build push if the
Registry is a build destination, before revoking the old token. Updating
credentials does not recreate running containers.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| Unauthorized or denied | Token validity, repository/package access, and whether the operation needs pull or push permission. Git source credentials and Registry credentials are separate. |
| Image or manifest not found | Registry host, namespace, repository, and exact tag or digest. A private registry may also hide an unauthorized repository this way. |
| Save succeeds but a pull or push fails | Connectivity and certificate trust on the executing Docker host or builder. Core credential validation does not verify every execution host. |
| Registry missing from a selector | Registry status, provider support for that operation, and your access. |
| No image update is detected | The deployed source must be a supported tag with a known applied digest; digest pins and Build artifacts use different update paths. |

Inspect the failed operation's logs before retrying. Confirm the resulting image
reference and application health after a successful deployment; see
[Update applications](/guides/application-updates).

## Choosing A Registry

Use DockerHub when:

- images are hosted on Docker Hub
- DockerHub repository/tag browsing is useful
- DockerHub credentials are required for private images

Use GitHub when:

- images are hosted on `ghcr.io`
- images belong to a GitHub user or organization namespace
- private GHCR packages need package read credentials

Use Custom when:

- images are hosted on a private OCI-compatible registry
- the registry uses a custom host or port
- the registry does not match DockerHub or GHCR behavior
