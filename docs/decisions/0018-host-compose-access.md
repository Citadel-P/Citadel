# 0018 · Separate Host directory discovery from project access

**Status** · Accepted

## Context

Users need to see whether Host files is configured before they can link a
project. Browsing a project can disclose filenames and private configuration.
Docker can present the same bridge gateway address for a browser using a
loopback port and for traffic forwarded by a proxy. The peer address alone
cannot distinguish those cases.

## Decision

Allow a human session with discovery permission to see directory IDs,
effective access and capabilities over direct HTTP. On nonlocal HTTP, set
`requiresSecureConnection` and disable project actions. Require the relevant
grants plus direct TLS, HTTPS verified for this request through a trusted
proxy, or unforwarded local HTTP for project reads and actions.

For a containerized Core reached through the bridge, verify the running
container through the local Docker socket. Match the gateway, loopback-only
port publication, configured public URL and request port. A loopback alias
must pass the host checks and match the browser origin when supplied.

## Consequences

Local users can link projects without installing a certificate. A private
address, forwarded HTTP or a port published on all interfaces cannot prove
local access. If Core cannot verify the publication, users can use HTTPS.
The exception leaves CORS policy and Agent TLS requirements unchanged.

## Evidence

[Connection examples](../content/docs/resources/stacks/host.md#connect-to-core) ·
[Host route tests](../../src/server/src/api/routes/host_stacks.rs) ·
[Proxy and origin checks](../../src/server/src/transport.rs) ·
[Local HTTP checks](../../src/server/src/transport/local_http.rs) ·
[Docker publication checks](../../src/infrastructure/docker/src/client/transport/local_identity/networking.rs)
