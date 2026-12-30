---
title: "TLS and secure Agent transport"
description: "Secure Citadel API, Agent, and Edge Agent communication."
---

Citadel transports browser sessions, Docker information, logs, configuration,
and Agent commands. Use TLS whenever that traffic leaves one trusted machine or
private network.

For the complete `.env` preparation workflow and application-setting reference,
see [Docker Compose configuration](/getting-started/configuration).

Citadel supports three Core transport modes:

| Mode | Use it for | Public traffic |
| --- | --- | --- |
| `ReverseProxy` | Recommended production setup | TLS ends at your reverse proxy |
| `Direct` | Production without a reverse proxy | TLS ends at Citadel Core |
| `Disabled` | Local development and isolated tests | Plain HTTP |

Request signing and Edge Agent enrollment authenticate Citadel components, but
they do not encrypt traffic. Keep those protections enabled and add TLS.

TLS for regular Platform Agents and inbound Build Pool Agents is optional.
Their default setup authenticates Core requests over HTTP to avoid requiring
certificate management on every Docker host. HTTP does not protect Agent
responses or traffic confidentiality, so use that default only on a trusted
private network or VPN. The Core UI/API and Edge Agent transport still follow
the Core transport mode selected below.

## Before you start

Choose public addresses for:

- the Citadel UI and API;
- the Edge Agent gRPC endpoint.

When Core uses HTTPS through a proxy (`ReverseProxy`) or serves TLS itself
(`Direct`), both `CITADEL_PUBLIC_URL` and `CITADEL_EDGE_PUBLIC_GRPC_URL` must be
HTTPS URLs. These modes describe Core's TLS setup; Agent connection types are
configured separately. Core validates both URLs at startup, even if the
Edge listener is not published. Without Edge Agents, you can set both to the
browser HTTPS URL and omit Edge port publishing and the gRPC proxy route.
Include each configured hostname in `CITADEL_HTTP_ALLOWED_HOSTS`. Before using
Edge Agents, configure a reachable gRPC endpoint and update the Edge URL to match.

Citadel Core keeps two internal listeners:

```text
8000  UI, API, WebSocket live updates, OIDC, webhooks, and health
8001  Edge Agent bidirectional gRPC
```

The public addresses may use one hostname when your proxy routes both
protocols, or separate ports/hostnames:

```text
https://citadel.example.com
https://citadel.example.com:8444
```

Certificate DNS names or IP subject alternative names must match the addresses
that clients actually use.

### Plan an HTTPS change

For a new installation, [protect the first sign-in](/getting-started/install#network-access)
before opening the public address. For an existing installation, schedule a Core
restart after updates and recovery have finished. Save the original configuration
securely, pin `CITADEL_IMAGE` to the running release and keep the same Docker
context, Compose project, volumes and update state. Include your existing
Compose files in their original order. If changing a registered installation,
check [update eligibility](/getting-started/install#network-access) before
adding a proxy service, network or certificate mount. When the chosen layout
requires [manual updates](/operations/upgrade-and-rollback#manual-updates),
omit the automatic update setting and mount on a **new installation**. For a
registered installation, use a host proxy to keep the supported layout.
Verify registration after any planned Core change.

Keep the [Direct Agent HTTPS policy](#secure-a-regular-agent) unchanged. After
recreating Core, check **Administration → Instance → Config → Runtime** and
verify that **Require HTTPS for Direct Agents** still has the intended value.

## Recommended: reverse proxy

Use this mode when you already run Caddy, Traefik, nginx, HAProxy, or another
TLS-capable proxy.

Choose the guide that matches where your proxy runs:

| Setup | Guide |
| --- | --- |
| Caddy in Docker, with automatic HTTPS | [Reverse proxy with Caddy](/operations/reverse-proxy-caddy) |
| Nginx in Docker, on a private proxy network | [Nginx in Docker](/operations/reverse-proxy-nginx) |
| Nginx installed directly on the Docker host | [Nginx on the host](/operations/reverse-proxy-nginx-host) |

The Docker examples add a proxy service and network to Citadel's Compose project.
They require [manual updates](/operations/upgrade-and-rollback#manual-updates)
for Core and bundled PostgreSQL. A proxy running on the host can keep the
supported Compose layout. Release checks are available with either approach.

Preserve API error responses through the proxy so Citadel can display their
details. For nginx, use `proxy_intercept_errors off;` in the Citadel proxy
location. Do not replace API failures with a maintenance page or an HTML fallback.

In this setup TLS ends at the proxy. The proxy routes the two protocols
to separate Core listeners on a private network.

```mermaid
flowchart LR
    accTitle: TLS termination and the two Core listeners
    accDescr: The browser and Edge Agent reach the proxy over HTTPS. The proxy forwards browser requests to Core over HTTP/1 on port 8000 and Edge gRPC over HTTP/2 on port 8001.
    Browser[Browser] -->|HTTPS| Proxy[TLS proxy]
    Edge[Edge Agent] -->|gRPC over TLS| Proxy
    Proxy -->|HTTP/1| API[Core API · 8000]
    Proxy -->|HTTP/2| GRPC[Core Edge · 8001]
```

To verify whether the public connection negotiated a [hybrid key exchange](#check-hybrid-tls-at-the-proxy),
check the proxy. Core sees only the upstream connection. [Direct Agents](#secure-a-regular-agent) use a separate
connection initiated by Core.

Set the Core environment:

```dotenv
CITADEL_TRANSPORT_MODE=ReverseProxy
CITADEL_PUBLIC_URL=https://citadel.example.com
CITADEL_HTTP_LISTEN_PORT=8000
CITADEL_EDGE_GRPC_LISTEN_PORT=8001

CITADEL_EDGE_PUBLIC_GRPC_URL=https://citadel.example.com

CITADEL_HTTP_TRUSTED_PROXIES=172.30.0.2
CITADEL_HTTP_FORWARDED_LIMIT=1
CITADEL_HTTP_ALLOWED_HOSTS=citadel.example.com;localhost;127.0.0.1
```

Set `CITADEL_HTTP_TRUSTED_PROXIES` to the stable address of the
immediate proxy. Multiple values are comma-separated. Use
`CITADEL_HTTP_TRUSTED_PROXY_NETWORKS` only for a dedicated, isolated
proxy subnet whose containers cannot be joined by untrusted workloads.
Configure at least one known proxy or known network.

The proxy must:

- send UI, API, WebSocket, OIDC, webhook, and health traffic to Core port `8000`;
- send Edge Agent gRPC traffic to Core port `8001` using HTTP/2/h2c;
- support WebSocket upgrades;
- preserve the public `Host`/HTTP2 `:authority`;
- forward `X-Forwarded-For` and `X-Forwarded-Proto`;
- disable buffering for long-lived gRPC and streaming requests;
- use idle timeouts longer than long-lived Citadel connections.

In `ReverseProxy` mode, Core accepts Edge gRPC connections only from a
configured proxy address or network. The proxy must replace client-supplied
headers and send one `X-Forwarded-Proto: https` and one `X-Forwarded-For`
with a valid IP chain within `CITADEL_HTTP_FORWARDED_LIMIT`. Missing or
duplicate headers cause HTTP 400 before enrollment or reconnect. Check custom
proxy rules before upgrading. These headers describe the public hop. The
private HTTP/2 connection from the proxy to Core is still cleartext.

Keep Core ports `8000` and `8001` on the private proxy network. If a proxy
installed directly on the host requires published ports, bind them to
`127.0.0.1` instead of every interface.

The installation's `docker-compose.yml` publishes the browser/API listener on
host loopback port `18000`. For a host proxy serving Edge Agents, also include
[the Edge overlay](/getting-started/configuration#edge-agent-access) to
publish port `18001`. The installer does not include a reverse proxy. A containerized proxy
needs a shared private Docker network and upstreams `server:8000` and
`server:8001`; its own `localhost` does not reach Core.

Configure the proxy, trusted proxy addresses, and public URLs before starting
Core in `ReverseProxy` mode. Use the Compose commands in the
[host Nginx](/operations/reverse-proxy-nginx-host),
[containerized Nginx](/operations/reverse-proxy-nginx), or
[Caddy](/operations/reverse-proxy-caddy) guide to include the required overlays.

The Edge Agent service name is:

```text
citadel.edge.v1.EdgeAgentService
```

Use it when your proxy supports service-based gRPC routing. Consult your
proxy's documentation for its exact HTTP/2 upstream syntax.

## Direct Core TLS

Use direct mode when Citadel Core should load and serve your certificate.
Direct mode serves HTTPS only; it does not open a separate HTTP redirect
listener.

Place the certificate and key in `./tls`, or set
`CITADEL_TLS_HOST_DIRECTORY` to another directory. The direct-TLS Compose
overlay mounts it read-only at `/etc/citadel/tls`. This extra mount requires
[manual updates](/operations/upgrade-and-rollback#manual-updates) for Core and
bundled PostgreSQL. Release checks still work. [Plan the change](#plan-an-https-change)
before editing your files or exposing ports.

This example includes Edge Agent access. Download only missing overlays into
your installation directory. Without Edge Agents, omit `compose.edge.yml` from
downloads and commands and use the browser URL for `CITADEL_EDGE_PUBLIC_GRPC_URL`.

```bash
test -e compose.direct-tls.yml || curl -fSL https://raw.githubusercontent.com/Citadel-P/Citadel/main/deploy/compose.direct-tls.yml -o compose.direct-tls.yml
test -e compose.edge.yml || curl -fSL https://raw.githubusercontent.com/Citadel-P/Citadel/main/deploy/install/compose.edge.yml -o compose.edge.yml
```

The example publishes both ports on all interfaces. Set `CITADEL_BIND_ADDRESS`
to a specific host address if access should be limited to that interface.

```dotenv
CITADEL_BIND_ADDRESS=0.0.0.0
CITADEL_HTTP_PORT=443
CITADEL_EDGE_PORT=8443

CITADEL_TRANSPORT_MODE=Direct
CITADEL_PUBLIC_URL=https://citadel.example.com
CITADEL_INTERNAL_BASE_URL=https://citadel.example.com
CITADEL_HTTP_LISTEN_PORT=8000
CITADEL_EDGE_GRPC_LISTEN_PORT=8001

CITADEL_EDGE_PUBLIC_GRPC_URL=https://citadel.example.com:8443
CITADEL_HTTP_ALLOWED_HOSTS=citadel.example.com;localhost;127.0.0.1

CITADEL_TLS_CERTIFICATE_PATH=/etc/citadel/tls/core-fullchain.pem
CITADEL_TLS_PRIVATE_KEY_PATH=/etc/citadel/tls/core-key.pem
```

From your installation directory, include the direct-TLS overlay to mount the certificates.
The base Compose file publishes the browser port and checks listener health;
the Edge overlay publishes the separate gRPC port. For an existing installation
with a healthy database, use `up -d --wait --no-deps server` on the last line to
recreate only Core.

```bash
docker compose \
  -f docker-compose.yml \
  -f compose.direct-tls.yml \
  -f compose.edge.yml \
  up -d --wait
```

Include these overlays in later Compose commands too.

The health check uses HTTPS over loopback and skips certificate verification.
Its only purpose is to verify that the local Core listener is ready; Core
validates the configured certificate during startup.

The PEM certificate file should contain the leaf certificate and required
intermediate certificates. The private key must match it.

The same Core certificate serves the API and Edge gRPC listeners. It must be
valid for the hosts in both `CITADEL_PUBLIC_URL` and
`CITADEL_EDGE_PUBLIC_GRPC_URL`.

## Script API access

The browser origin (`CITADEL_PUBLIC_URL`) and Script API origin
(`CITADEL_INTERNAL_BASE_URL`) serve different clients. With a reverse proxy, the
internal default is cleartext loopback on the HTTP listener port; allow
`127.0.0.1` explicitly in `CITADEL_HTTP_ALLOWED_HOSTS`. With Direct TLS, that
listener accepts HTTPS only, so set `CITADEL_INTERNAL_BASE_URL` explicitly to
`https://citadel.example.com` as above. Core's container must resolve and reach
that endpoint, and the certificate must match its hostname.

Use a publicly trusted certificate with its intermediate chain for this setup.
The Script Deno subprocess runs with a cleared, restricted environment:
Core's Agent CA settings do not apply, and `DENO_CERT` and
`DENO_TLS_CA_STORE` are not forwarded to it. The shared process runner may pass
`SSL_CERT_FILE`/`SSL_CERT_DIR`, but that does not select Deno’s system trust store;
[Deno defaults to Mozilla roots](https://docs.deno.com/runtime/reference/env_variables/). Custom/private-CA trust for
Script API calls is not currently configurable through this path. Agent CA
trust is a separate setting and does not establish Deno trust. Do not bypass
certificate or hostname verification.

Create a disabled [Script](/resources/scripts#test-run) with a **Run as** identity
that can read Platforms. Save it and select **Test** to make a real API request.

```typescript
const result = await citadel.api.listPlatforms();
console.log("Accessible Platforms:", result.platforms.map(platform => platform.name));
```

In **Runs**, check for the expected Platform names or an empty list if no
Platforms are accessible. `400 Invalid host` indicates the internal hostname
is absent from the allowed-host list. TLS failures require a reachable HTTPS
origin with a matching, publicly trusted certificate and chain.

## Local development

Use cleartext only when the network is intentionally isolated:

```dotenv
CITADEL_TRANSPORT_MODE=Disabled
CITADEL_PUBLIC_URL=http://localhost:18000
CITADEL_HTTP_LISTEN_PORT=8000
CITADEL_EDGE_GRPC_LISTEN_PORT=8001
CITADEL_EDGE_PUBLIC_GRPC_URL=http://localhost:18001
CITADEL_HTTP_ALLOWED_HOSTS=localhost;127.0.0.1;host.docker.internal
```

The source-development Compose setup maps both listeners to loopback host ports
`18000` and `18001`. The published-image installer exposes only `18000` unless
you include `compose.edge.yml`. This gRPC URL is local-only; remote Agents need a
reachable, secured address. Citadel logs a warning while this mode is active. Do not expose this setup to
an untrusted LAN or the internet.

## Secure a regular Agent

Regular Platform Agents and inbound self-managed Build Pool Agents are gRPC
servers. They authenticate Core requests over HTTP by default and require no
certificate variables. Core's browser and Edge TLS modes do not change this policy.

To require HTTPS, first configure TLS on every regular Agent and inbound Build Pool
Agent and update their addresses to `https://`. Check any deployment-supplied
`CITADEL_CORE_AGENT_ADDRESS` too. Enable **Require HTTPS for Direct Agents** in
**Administration → Instance → Config → Runtime**, save and restart Core.

If you manage this policy through the deployment, set
`CITADEL_CORE_AGENT_ALLOW_INSECURE=false` and recreate Core. Setting it to
`true` permits HTTP for all Direct Agents, even when the saved setting requires
HTTPS. Either value [overrides the saved setting](/operations/instance-settings#deployment-overrides)
and locks the control. Leave the variable unset to manage it in the UI.

Copy `<generated-agent-id>` from this Platform’s Agent Setup command. Keep the
same ID when changing its address or certificates. Example Agent environment:

```dotenv
CITADEL_AGENT_TLS_MODE=Direct
CITADEL_AGENT_PORT=9000
CITADEL_AGENT_TLS_CERTIFICATE_PATH=/etc/citadel/tls/agent-fullchain.pem
CITADEL_AGENT_TLS_PRIVATE_KEY_PATH=/etc/citadel/tls/agent-key.pem
CITADEL_CORE_PUBLIC_KEY=the-public-key-shown-by-citadel
CITADEL_AGENT_ID=<generated-agent-id>
```

For an existing Agent, [preserve its deployment settings](/operations/agent#prepare-to-replace-an-agent)
and add the TLS mount and variables. For a new Agent, adapt the example below.
Use the complete image reference from **Agent Setup**, your own paths, public key,
Agent ID and a [restricted port binding](/operations/agent#restrict-the-published-port)
reachable from Core.

```bash
docker run -d \
  --name citadel-agent \
  --restart=always \
  --label com.citadel.system=true \
  --label com.citadel.system-role=agent \
  -p 192.168.1.25:9000:9000 \
  -v /var/run/docker.sock:/var/run/docker.sock \
  -v /:/host:ro \
  -v /path/to/agent-tls:/etc/citadel/tls:ro \
  -e CITADEL_AGENT_TLS_MODE=Direct \
  -e CITADEL_AGENT_PORT=9000 \
  -e CITADEL_AGENT_TLS_CERTIFICATE_PATH=/etc/citadel/tls/agent-fullchain.pem \
  -e CITADEL_AGENT_TLS_PRIVATE_KEY_PATH=/etc/citadel/tls/agent-key.pem \
  -e CITADEL_CORE_PUBLIC_KEY="..." \
  -e CITADEL_AGENT_ID="<generated-agent-id>" \
  AGENT_IMAGE
```

Configure the Platform or inbound Build Pool endpoint with the exact DNS name
or IP covered by the certificate:

```text
https://docker-host.internal.example:9000
```

Core signs the opening of each Direct RPC. Several health probes can share
one signed stream. Keep `CITADEL_CORE_PUBLIC_KEY` configured when using TLS.

### Regular Agent behind a proxy

Use the proxy's HTTPS address in the Platform or Build Pool. Core verifies
the certificate for that address. With TLS passthrough the Agent serves the
certificate. With TLS termination the proxy serves it and can read the traffic.
Configure the proxy to verify the Agent's certificate on a second TLS connection,
or isolate the cleartext HTTP/2 upstream on a trusted network. Keep the Agent
port private and preserve gRPC method paths, signed metadata and bidirectional
streams. Core's HTTPS requirement covers its own connection to the proxy.

### Private CA for regular Agents

If Agent certificates use a private CA, mount the CA's public certificate into
Core. Adding this bind mount requires
[manual updates](/operations/upgrade-and-rollback#manual-updates) for Core and
bundled PostgreSQL.

```yaml
services:
  server:
    volumes:
      - ./tls/agent-ca.pem:/etc/citadel/tls/agent-ca.pem:ro
```

Set:

```dotenv
CITADEL_CORE_AGENT_CA_CERTIFICATE_PATH=/etc/citadel/tls/agent-ca.pem
```

The bundle may contain multiple CA certificates. Citadel still validates the
Agent hostname, validity dates, chain, and server-authentication usage.

### Connection-bound Direct sessions

For a Direct Platform or inbound Build Pool with end-to-end TLS, you can
authenticate once per connection. Keep the existing Agent ID, Core public
key and HTTPS certificate setup. TCP passthrough works. TLS termination,
including a proxy that re-encrypts traffic, requires the default signed
request policy. Bound sessions require HTTP/2, TLS 1.3 and X25519MLKEM768.

1. Create a private directory on the Agent host. In that directory, run
   `citadel-agent direct-init-key direct.key` with the matching Agent binary.
   It creates an owner-only 32-byte seed, refuses to replace an existing file
   and prints the public key. To display the key again, use
   `citadel-agent direct-public-key direct.key`.
2. Transfer only the printed public key through a trusted channel. Open
   **Agent Setup** on the Platform or saved inbound Build Pool. Under
   **Manage Direct identity**, paste the key and select **Enroll identity**.
   Changes take effect immediately, independently of other form edits.
3. Copy the updated Docker command and replace the TLS and identity directory
   paths. The command mounts the directory containing `direct.key` read-only
   and sets `CITADEL_DIRECT_IDENTITY_FILE`. For a Build Pool it also sets
   `CITADEL_DIRECT_TARGET_KIND=BuildAgentPool`. Keep these mounts when replacing
   the container. Start the Agent and use its HTTPS address in Core.
4. Reopen Agent Setup after Core connects. Check the SHA-256 fingerprint and
   the active session’s key exchange. Handshake counts are local to the
   running Core. Local liveness alone does not test authentication.

**File management.** Operators can instead mount a protected directory
read-only into Core and set `CITADEL_DIRECT_ENROLLMENTS_FILE` to a nonempty
file inside it. Use one line per target, with the UUID from Agent Setup.

```text
<platform-id>=<agent-public-key>
BuildAgentPool/<pool-id>=<agent-public-key>
```

Core checks for changes every second. Replace the file atomically. Use
`revoked` in place of a key to disconnect that target. Removing an entry
also persists a revocation. Removing the variable revokes file-managed
targets on restart. A missing, empty or malformed configured file blocks
startup and disconnects file-managed targets on reload. Core disconnects
affected sessions as soon as it processes a file change, even while another
database write is pending. This includes existing signed sessions when a
target first appears in the file. If a write fails, those targets stay
unavailable while Core retries. Only the latest file's keys can become active
after commit. Manage each target
through a single source. The UI cannot overwrite file-managed policies and
the file cannot claim an existing UI policy.

**Rotation and revocation.** Use **Replace identity** or update the file
with a new public key for the same target. Use a fresh private directory
and restart the Agent with the corresponding seed. **Revoke access**
disconnects streams and blocks new calls. **Use signed requests** explicitly
removes the pin and re-enables access under the default policy. Reconfigure
the Agent to match. Never retry interrupted mutations without checking their
status. Changing the TLS certificate alone does not require identity rotation.

Core stores public keys, policy revisions and revocations in PostgreSQL.
Before reconnecting a restored database, reconcile it with current revocations
and the operator file. Keep Agent seeds separately. After rotating Core’s
signing key, update the trusted public key on every Agent. Stop an Agent
immediately if its trusted Core key is compromised.

## Secure an Edge Agent

Edge Agents do not need server certificates because they open the connection
to Core.

For a publicly trusted Core or reverse-proxy certificate:

```dotenv
CITADEL_CORE_URL=https://citadel.example.com
```

Use the URL generated by Citadel enrollment. It points to
`CITADEL_EDGE_PUBLIC_GRPC_URL`, which may differ from the browser URL.

### Private CA for Edge Agents

Mount only the CA public certificate:

```bash
-v /path/to/core-ca.pem:/etc/citadel/tls/core-ca.pem:ro
```

Add:

```dotenv
CITADEL_EDGE_CORE_CA_CERTIFICATE_PATH=/etc/citadel/tls/core-ca.pem
```

Use a public PEM bundle up to 1 MiB for each Agent CA setting. Core and
Edge load the files at startup and reject invalid certificates or private keys.
Trust is added to the system roots. Restart the affected process after changing
its bundle. Keep the private key on the issuing system.

For Swarm node Agents, mount the public CA file on Core and set
`CITADEL_NODE_AGENT_CA_CERTIFICATE_PATH`. Node setup requires an HTTPS Edge URL
when a CA is configured. Core copies only the certificates into a Docker Config.
The resulting bundle must fit the 1000 KiB Swarm Config limit.
Existing services keep their current Config until redeployed.

For cleartext communication on a trusted private network, use:

```dotenv
CITADEL_CORE_URL=http://host.docker.internal:8001
```

The URL scheme selects the transport. `http://` enables cleartext HTTP/2;
`https://` enables TLS. Citadel never bypasses certificate validation for an
HTTPS URL.

## Related URL settings

Keep these values consistent with the public deployment:

```dotenv
CITADEL_JWT_ISSUER=https://citadel.example.com
CITADEL_JWT_AUDIENCE=https://citadel.example.com
```

When explicit CORS origins are needed, configure them by index:

```dotenv
CITADEL_HTTP_CORS_ORIGIN_0=https://citadel.example.com
```

Changing JWT issuer or audience invalidates existing access and refresh tokens.
Users must sign in again.

OIDC providers must register Citadel's HTTPS callback:

```text
https://citadel.example.com/api/v1/authentication/oidc/<provider-id>/callback
```

## Agent authentication

Use the same build of Core and Agent. Citadel requires both Ed25519 and
ML-DSA-44 signatures on requests in the default Direct mode and on Edge
challenges during enrollment and reconnect. [Connection-bound Direct
sessions](#connection-bound-direct-sessions) authenticate the connection
during setup and require hybrid TLS key exchange. With default signed
requests, keep TLS enabled to protect the contents of requests, replies
and streams.

- **Direct Agents and inbound Build Pools** use the complete
  `CITADEL_CORE_PUBLIC_KEY` from Core setup. When replacing an Ed25519-only
  deployment, copy the new value and keep the existing `CITADEL_AGENT_ID`.
  The same backed-up 32-byte signing root produces the same pair of keys.
  After rotating Core’s signing key, replace the public key in each Direct
  Agent’s environment and recreate the Agent with the same ID and storage.
  Verify that health checks recover. Rotation on Core cannot remove the
  previous key from an offline Agent. If the previous key was compromised,
  isolate the affected listeners until their pinned keys have been replaced.
  A gRPC proxy must pass the full `x-signature-bin` value (3,312 Base64
  characters) along with the other request headers.
- **Edge Agents and Edge Build Pools** register their public key at enrollment.
  Keep the Agent volume and matching Core binding for subsequent restarts.
  An older single-key binding requires [fresh enrollment](/operations/edge-agent#enrollment).
  Changing the TLS certificate does not update that binding.

## Hybrid TLS key exchange

Core and Agents automatically prefer `X25519MLKEM768` on TLS 1.3 connections.
This combines classical and post-quantum key exchange. A peer can still
negotiate a classical group such as `X25519`. The TLS preference itself
requires no additional setting, certificate change or Agent re-enrollment.

Outbound HTTPS clients that use the process default share this preference.
Core's SQLx client also prefers hybrid key exchange when
[PostgreSQL TLS is enabled](/reference/environment-variables#verify-an-external-postgresql-server).
This preference does not enable TLS, change certificate verification or affect Agent signatures.

Check **Instance → Config → Control plane security → Technical details** for
the current API connection and **Platform → Security** for an authenticated
Edge session. **Hybrid key exchange** describes only the handshake Core observed.
**Hybrid (PQC)** under Agent authentication refers to signatures. With
**HTTPS via proxy**, the trusted proxy reported HTTPS for the request,
and Core cannot see the public key exchange.
A terminating proxy negotiates each hop independently. Check the proxy for
the public connection. Default signed Direct requests do not report the
negotiated group. For an active connection-bound Direct session, **Agent
Setup** shows the negotiated group. This mode requires `X25519MLKEM768`.

### Check hybrid TLS at the proxy

The first TLS endpoint, including a CDN, can read the request. Each new TLS
connection has its own certificate and key exchange. In `ReverseProxy` mode
the examples use cleartext HTTP and h2c to Core. Restrict those listeners to
loopback or an isolated proxy network. Across an untrusted network, use
[Direct Core TLS](#direct-core-tls) with TCP passthrough. If the proxy must
terminate TLS and open a new TLS connection to Core, verify Core's certificate
chain and hostname, preserve HTTP/2 for Edge gRPC and omit forwarded headers
on the Direct listener. [Connection-bound Direct sessions](#connection-bound-direct-sessions)
require passthrough if you place a proxy in front of the Agent.

Enable TLS 1.3 and keep a classical fallback for clients that need it.
Check the TLS library in the running proxy image, which can differ from the host.

| Proxy | Recommended settings |
| --- | --- |
| [Nginx](https://nginx.org/en/docs/http/ngx_http_ssl_module.html#ssl_ecdh_curve) | With OpenSSL 3.5 or later, keep `ssl_ecdh_curve auto` unless you need a custom list. If you restrict groups, include `X25519MLKEM768:X25519:prime256v1`. Validate with `nginx -t` before reloading. Log `$ssl_curve` to see the negotiated group. |
| [Caddy](https://caddyserver.com/docs/caddyfile/directives/tls) | Use a current build and keep the default curves. Check for a custom `curves` list that excludes `x25519mlkem768`. |
| [Traefik](https://doc.traefik.io/traefik/reference/routing-configuration/http/tls/tls-options/) | Leave `curvePreferences` unset on current builds to use Go's defaults. If you restrict the list, include `X25519MLKEM768` alongside your classical groups. |

Test each public hostname, including a separate Edge hostname, with an
[OpenSSL 3.5+ client](https://docs.openssl.org/3.5/man1/openssl-s_client/).
For a private CA, add `-CAfile /path/to/ca.pem`.

```bash
host=citadel.example.com
openssl s_client -connect "$host:443" -servername "$host" \
  -verify_hostname "$host" -verify_return_error -tls1_3 \
  -groups X25519MLKEM768 -alpn h2 -brief </dev/null
```

A successful verified handshake with only that group offered confirms hybrid
support for this probe. Repeat without `-groups X25519MLKEM768` to see the
normal selection for this client. Check the proxy logs for actual browser or
Agent sessions. TLS 1.3 alone does not establish which group was selected.

## Certificate renewal

Citadel does not issue or renew certificates.

To renew a direct Core or regular Agent certificate:

1. Replace the mounted certificate and key files.
2. Restart the affected container.
3. Verify its health and connection status.

Citadel warns at startup when a direct certificate expires within 30 days.

## Troubleshooting

### Core rejects proxy configuration

Confirm that `CITADEL_HTTP_TRUSTED_PROXIES` or
`CITADEL_HTTP_TRUSTED_PROXY_NETWORKS` identifies the immediate proxy-to-
Core connection. Do not enter public client networks.

### OIDC redirects to HTTP

Confirm:

- `CITADEL_PUBLIC_URL` uses HTTPS;
- Core is in `ReverseProxy` mode;
- the immediate proxy is trusted;
- the proxy sends `X-Forwarded-Proto: https`.

### Edge Agent reports an HTTP/2 error

Verify that `CITADEL_CORE_URL` points to the public Edge gRPC endpoint, not
automatically to the UI endpoint. Confirm that the proxy forwards the Edge
Agent gRPC service to Core port `8001` without HTTP/1.1 downgrade or buffering.

### Certificate is not trusted

For a public certificate, verify that the full intermediate chain is served.
For a private CA, mount the CA public certificate into the correct client:

- Agent CA into Core for regular Agents;
- Core/proxy CA into Edge Agents.

### Certificate name mismatch

The hostname or IP in the configured URL must appear in the certificate subject
alternative names. Changing only the URL scheme does not fix a name mismatch.

### Agent endpoint is rejected as insecure

Check the [Direct Agent HTTPS policy](#secure-a-regular-agent). If HTTPS is
required, configure TLS on the Agent and use its `https://` endpoint. Changing
Core's policy affects every Direct Agent.

Citadel does not provide a certificate-validation bypass.

## Request and login limits

Core limits each client IP to 600 requests per minute by default, configurable
with `CITADEL_HTTP_REQUESTS_PER_MINUTE`. When Core serves the frontend, GET and
HEAD requests for bundled files under `/assets/` have a separate per-IP budget
of four times this value (2,400 per minute by default). Loading scripts and
styles therefore leaves the regular budget available for pages and API calls.
Both budgets count toward the global ceiling.

Login, initial setup and public MFA
requests also share a 20-attempt per-client minute budget. Password verification
allows five attempts per account per minute; a successful verification resets
that account's budget. Username and email aliases share the same account limit.
These bounded, in-memory limits reset when Core restarts. Authentication failures
return generic errors and throttled requests return HTTP 429 with `Retry-After`.

Forwarded client addresses are used only behind configured trusted proxies,
walking the forwarded chain from the nearest hop. Configure the proxy to append
or replace `X-Forwarded-For` correctly. Clients behind one NAT share an IP budget.
A global ceiling of 100 times the configured client budget also protects Core
from aggregate overload. `/health` liveness probes are exempt from these traffic
budgets. `/ready` dependency probes use the normal limits and allow at most four
concurrent checks; excess concurrent probes receive HTTP 503 without querying
PostgreSQL or Docker.

## Browser security headers

Core adds `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, and
`Referrer-Policy: strict-origin-when-cross-origin` to responses on its main HTTP
listener, including the bundled frontend and API errors. The Edge gRPC listener
omits these browser headers and the report-only CSP below. Both listeners retain
HSTS in direct TLS mode. Embedding Citadel in an iframe is intentionally
blocked. Streaming bodies and WebSocket upgrades are not buffered or rewritten.

The `Content-Security-Policy-Report-Only` header reports browser violations but
**does not block** scripts or connections. No reporting endpoint is configured.
Do not treat it as an enforced XSS protection policy. If you add an enforced CSP,
verify editors, charts, logs, terminals, sign-in, and reconnects before deployment.
See [MDN's CSP guide](https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/CSP).

Reverse proxies should preserve Core's headers. A separately hosted frontend
needs its own response headers and CSP allowing its API and WebSocket origins;
headers on API responses do not protect a page served by another host.

In `ReverseProxy` mode, Core does not emit `Strict-Transport-Security`. Configure
HSTS at the HTTPS reverse proxy or CDN. The Nginx guides set
`Strict-Transport-Security: max-age=31536000` on HTTPS responses, including errors.
This tells browsers to use HTTPS for the host for one year; it does not include
subdomains or request preloading. If a CDN manages HSTS, avoid adding a duplicate
header at the origin proxy.

After deploying, inspect the public frontend response through the full proxy chain:

```bash
curl --silent --show-error --dump-header - --output /dev/null https://citadel.example.com/
```

Expect `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`,
`Content-Security-Policy-Report-Only`, and `Strict-Transport-Security`. If headers
are missing or duplicated, compare the response from Core with the public response
and check proxy/CDN header rules. Nginx forwards Core's browser headers by default;
it needs no matching `add_header` directives for them. See Nginx's
[response header forwarding](https://nginx.org/en/docs/http/ngx_http_proxy_module.html#proxy_hide_header)
and [add_header](https://nginx.org/en/docs/http/ngx_http_headers_module.html#add_header)
documentation.

Cookie-based logout requires an `Origin` matching the configured public origin or an explicitly allowed CORS origin. Requests with a missing or foreign Origin are rejected before revoking the session, including when secure cookies use `SameSite=None`. API clients that use the refresh cookie must supply the trusted Origin on logout. An explicitly configured Host allowlist is enforced even when TLS mode is Disabled.
