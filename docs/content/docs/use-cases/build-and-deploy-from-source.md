---
title: "Build and deploy Docker images from source"
description: "Publish a Docker image from a Git commit, deploy it on another server and choose which environments follow new builds automatically."
---

You maintain a small website that announces planned maintenance. When the
window changes, you want to edit the announcement once in Git, check the
result on a preview host and put the same image into service. Rebuilding
it on the public server would leave you wondering whether you published
the version you reviewed.

A Citadel Build Project turns the committed files into an image. A private
Registry holds the published build. Two Deployments use that Build Project
as their image source, each with its own release decision.

```mermaid
flowchart LR
    accTitle: One published image for two deployments
    accDescr: Citadel builds a commit on a Docker Platform or Build Pool and pushes the image to a registry. Preview and production pull the published image independently.
    Git[Git commit] --> Project[Build Project]
    Project --> Builder[Docker builder]
    Builder -->|Push| Registry[Private registry]
    Registry --> Preview[Preview]
    Registry --> Production[Production]
```

**Community** supports the entire manual path on existing Docker Platforms.
**Team** adds webhook builds and automatic redeployment with **Automated
Operations**. Running a build on an external Build Pool requires **Elastic
Build Execution**.

## A page that identifies its release

The [Git repository](/resources/git-repositories) has a `main` branch
and two files at its root. The release number in `index.html` gives you
something to check from a browser, even without access to Citadel.

```html
<!doctype html>
<html lang="en">
  <meta charset="utf-8">
  <title>Maintenance schedule</title>
  <h1>Planned maintenance</h1>
  <p>Saturday, 02:00–02:30 UTC. Downloads will be unavailable.</p>
  <footer>Schedule revision 1</footer>
</html>
```

The `Dockerfile` packages only the published page. BusyBox serves it on
port 8080 as a numeric, unprivileged user. The health check requests the
same page from inside the container.

```dockerfile
FROM busybox:1.37
COPY index.html /www/index.html
USER 10001:10001
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s --retries=3 CMD wget -q -O /dev/null http://127.0.0.1:8080/ || exit 1
CMD ["httpd", "-f", "-vv", "-p", "8080", "-h", "/www"]
```

This example uses private test hosts. For a public site, an HTTPS reverse
proxy can serve the page while the container port stays restricted to
the proxy. Hosting the announcement separately from the service undergoing
maintenance keeps it available during the work.

## Publishing the image

The example uses an administrator account, a synchronized repository with
read access and three Docker Standalone Platforms of the same architecture.
`Build Docker` uses Core's Local connector. `Preview Docker` and `Web Docker`
each have port 8080 free on a private test network. Restrict access before
deploying. The [port mappings](https://docs.docker.com/engine/network/port-publishing/)
below publish on all host interfaces by default.
The [private registry](/resources/registries) is reachable at
`registry.example.com:5000`. The builder needs permission to push
`ops/maintenance`, and both targets must be able to pull it. Use a
Registry credential scoped to this repository. Replace the example
hostname with your registry's address and make sure all three Docker
engines trust its TLS certificate.

Under **Build Projects → Add Build**, `maintenance-page` connects the source
and the destination. The Registry supplies the hostname. Putting it into
**Image repository** as well would repeat it in the final reference.

| Project setting | Value |
| --- | --- |
| Git Repository and Branch | The application repository, `main` |
| Context and Dockerfile | `.` and `Dockerfile` |
| Builder | **Docker platform** on `Build Docker` (Local connector) |
| Push to registry | On |
| Container Registry | `private-images` |
| Image repository | `ops/maintenance` |
| Tags | `{branch}-{shortSha}` |

![Build Project runner with publishing enabled for ops/maintenance and a branch and commit tag](../../../public/screenshots/build-output.png)
![Build Project runner with publishing enabled for ops/maintenance and a branch and commit tag](../../../public/screenshots/build-output-dark.png)

Save the enabled project. The first manual **Build** resolves `main` to
a commit. In **Runs**, a successful example shows commit `a1b2c3d4e5f6`
and a tag ending in `main-a1b2c3d4e5f6`. The suffix is the first 12 characters of the resolved
SHA. Rebuilding a commit can move that tag, so the image digest, when
available, is the stronger check that two hosts received the same image.

![A successful manual run with its source commit, published image and exit code](../../../public/screenshots/build-run.png)
![A successful manual run with its source commit, published image and exit code](../../../public/screenshots/build-run-dark.png)

A local-only build can succeed without publishing anything. The cross-host
workflow depends on **Push to registry** and a published image reference.
The run log shows whether publication and updates to linked consumers
completed.

### Moving builds off application hosts

An existing Docker Platform can serve as a dedicated builder. For separate
builder infrastructure, a [Build Pool](/resources/build-pools) connects
to a self-managed VM through an inbound or Edge Agent. Selecting **Build
pool** changes where the project runs. The Registry and the two Deployments
stay the same.

For an Agent or Build Pool, Core limits the [Git archive to 12 MiB](/resources/builds#build-context-size)
before it reaches the 16 MiB transport limit. The archive step ignores
`.dockerignore`. For a larger repository, narrow the **Context** directory
to the files you need. Keep the Dockerfile inside it and specify its path
relative to the repository root.

## Preview and production on separate schedules

In **Deployments → Add Deployment**, each target gets its own container.
Here the two hosts can use the same port because they run separate Docker
engines.

| Setting | Preview | Production |
| --- | --- | --- |
| Name | `maintenance-preview` | `maintenance-live` |
| Platform | Preview Docker | Web Docker |
| Image Source | **Build** | **Build** |
| Build | `maintenance-page` | `maintenance-page` |
| Networks and Ports | `bridge`, `8080:8080/tcp` | `bridge`, `8080:8080/tcp` |
| Redeploy On Build | Off initially | Off |

The first **Deploy** on each host establishes revision 1. This request
runs on each Docker host and checks the published port.

```sh
curl -fsS http://127.0.0.1:8080/ | grep 'Schedule revision'
```

Now the window moves to 03:00–03:30 UTC. The next commit updates the
announcement and changes the footer to `Schedule revision 2`. Once you
build it, the two running pages still show revision 1.

In [build image details](/resources/builds#deployments), **desired** means
the published artifact selected for the next deployment. **Applied** is
the artifact from the last successful deployment on that host.

| Point in the release | Desired image | Applied on preview | Applied on production |
| --- | --- | --- | --- |
| First deployment | Revision 1 | Revision 1 | Revision 1 |
| Second build published | Revision 2 | Revision 1 | Revision 1 |
| Preview redeployed | Revision 2 | Revision 2 | Revision 1 |
| Production redeployed | Revision 2 | Revision 2 | Revision 2 |

After **Redeploy** on preview, check the page for the new time and
revision. Each successful publication can change the desired image on
both Deployments. Keep the build queue quiet between approval and release
if production must run the exact image you reviewed.

Before **Redeploy** on production, compare its desired digest with the
one applied on preview. If they differ, review the new image first.
If a digest is missing, verify the registry digest independently before
relying on a tag. After deployment, compare both applied digests and
repeat the HTTP check on `Web Docker`. A manual redeploy takes the
current desired artifact. Approving a preview does not lock that choice.

## Automating the preview

Once the manual release works, two independent settings remove the routine
work from preview while keeping production under manual control.

- In the [Build Project webhook](/guides/webhooks#build-webhooks), select
  GitHub, choose GitHub HMAC SHA-256 and set the branch filter to `main`.
  Copy the generated secret before saving. In GitHub, send JSON push
  events to the project's HTTPS listener with that secret and TLS
  verification enabled. A matching push queues a build.
- **Redeploy On Build** on `maintenance-preview` applies the newly published
  image after a successful build. `maintenance-live` keeps its pending image
  until you redeploy it.

A webhook-triggered pool build needs both Team capabilities listed above.
Restrict who can merge into the branch before enabling unattended builds.
The builder runs instructions from the repository.

## Following a release through Citadel

A successful push, a finished build and a running page are separate events.
On the next edit, **Runs** should show the webhook trigger and resolved
commit. The preview Deployment's **Activities** and applied artifact identify
the rollout. The response from the preview URL confirms what a visitor sees.

Only one run can be active per project. If another push arrives mid-build,
check the [delivery result](/resources/builds#webhooks) and compare the
completed commit with `main` before starting another run. If the image
published but preview still shows the old revision, check the pending
artifact and deployment logs. A failed redeploy can leave the build
successful and the new artifact pending.
