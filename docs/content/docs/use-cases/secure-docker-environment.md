---
title: "Secure a Docker environment across remote hosts"
description: "Check how remote Agents connect, see where post-quantum cryptography applies and introduce workload protections without disrupting running applications."
---

Your public application runs on a VPS. A small Swarm behind the office
router hosts internal services. Before adding another
application, you want to know who can send Docker commands to each host
and how much access a new container could get.

There are two decisions to make. The first is how Core and the Agents
establish trust across the network. The second is which container settings
you accept when a release reaches Docker. You can review each independently
and introduce stricter rules while the existing applications keep running.

```mermaid
flowchart LR
    accTitle: The two remote management connections
    accDescr: Core connects to the Direct Agent on the VPS. The office Edge Agent initiates a connection to Core. Each Agent talks to its own local Docker engine.
    Core[Citadel Core] -->|HTTPS| Direct[Direct Agent]
    Direct --> VPS[Docker on VPS]
    Edge[Edge Agent] -->|HTTPS| Core
    Edge --> Office[Office Docker]
```

**Community** includes Agent authentication, Platform policies, findings
and periodic checks. **Team** with **Custom access control** adds
per-workload overrides and delegated policy management. The example uses
an administrator account, matching Core and Agent builds, Docker Standalone
on the VPS and a Swarm manager at the office. Both hosts are already
[connected as Platforms](/resources/platforms).

## Keeping Docker management private

Core can reach a restricted listener on the VPS, so that host runs a
[Direct Agent](/operations/tls-and-secure-agent-transport#secure-a-regular-agent).
The office allows outbound traffic and uses an
[Edge Agent](/operations/tls-and-secure-agent-transport#secure-an-edge-agent)
on the manager. Its outbound gRPC connection uses Core's HTTPS Edge
endpoint over HTTP/2. Neither location needs a public Docker API.
Direct access to the [Docker daemon](https://docs.docker.com/engine/security/) remains a separate
privilege. Someone who controls the daemon directly can make changes
outside Citadel's policies.

On the VPS, **Platform → Security** shows the configured endpoint and
authentication algorithms. A signed request sent over plain HTTP still
exposes its contents. The VPS uses HTTPS with a trusted certificate
matching the Agent address.

Before requiring HTTPS, test every Direct Agent and inbound Build Pool
at its HTTPS address, including any `CITADEL_CORE_AGENT_ADDRESS` supplied
by your deployment. An HTTP-only target will lose connectivity. Under
**Administration → Instance → Config → Runtime**, enable **Require HTTPS
for Direct Agents**, save and restart Core.

If you [manage this policy through the deployment](/operations/tls-and-secure-agent-transport#secure-a-regular-agent),
set the following variable and recreate Core. This overrides and locks
the UI setting. The office Edge endpoint has its own TLS configuration.

```dotenv
CITADEL_CORE_AGENT_ALLOW_INSECURE=false
```

The first check after the restart is that both Platforms are **Online**
with fresh observations. The connection details answer a more specific
question about how the traffic is protected.

## Where post-quantum cryptography applies

Post-quantum cryptography (PQC) plays two roles in these connections.
One helps verify who signed a message. The other helps establish the
keys that TLS uses to keep a connection private.

| Question | What Citadel uses |
| --- | --- |
| Did the expected peer sign this message? | Core signs requests in the default Direct mode. Edge Agents sign enrollment and reconnect challenges. Both require Ed25519 and [ML-DSA-44](https://csrc.nist.gov/pubs/fips/204/final) signatures. |
| How did the TLS peers establish a shared secret? | Core and Agents prefer `X25519MLKEM768` with TLS 1.3. It combines X25519 with [ML-KEM-768](https://csrc.nist.gov/pubs/fips/203/final). Ordinary TLS connections can still negotiate a classical group. |

### Reading the evidence for one connection

On the office Platform, **Security → Edge Agent connection** shows the
authenticated session observed by the responding Core. **Hybrid (PQC)**
with **Verified** confirms that Core checked both Agent signatures.
In this example, **Hybrid key exchange** separately confirms that TLS
negotiated `X25519MLKEM768`. The **Authenticated
since** timestamp helps you check that you're looking at the new session
after a reconnect.

![Example Edge Agent connection showing TLS 1.3, the observed X25519MLKEM768 hybrid key exchange and the authentication time](../../../public/screenshots/edge-hybrid-tls.png)
![Example Edge Agent connection showing TLS 1.3, the observed X25519MLKEM768 hybrid key exchange and the authentication time](../../../public/screenshots/edge-hybrid-tls-dark.png)

If a proxy terminates TLS and opens a second connection to Core, the
evidence here covers the second connection. The proxy has the information
about the first. **Unknown** means Core lacks evidence for that connection.
The browser's API connection has its own details under **Instance → Config →
Control plane security → Technical details**.

On the VPS, the default Direct connection shows its configured scheme and
signature algorithms. That display cannot confirm the negotiated TLS group.
If you require hybrid key exchange on this link, Citadel also supports
[connection-bound Direct sessions](/operations/tls-and-secure-agent-transport#connection-bound-direct-sessions).
They require an enrolled Agent identity, end-to-end TLS 1.3, HTTP/2 and
`X25519MLKEM768`. TLS termination in the middle prevents this mode from
working. **Agent Setup** shows the active bound session's fingerprint
and key exchange.

These checks describe the management connections. Your application's
public HTTPS endpoint, database connection and stored backups each need
their own review.

## Introducing a workload policy

The VPS hosts a Docker Standalone Stack. The next release is a good
opportunity to check how the service runs. Under **Platform → Security**,
you choose **Evaluate**, start with **Standard** and select **Save
protections**. Citadel reports configurable violations during operations
and checks deployed workloads without restarting them. Built-in safeguards
can still reject unsafe operations.

For example, the maintenance page from the [build workflow](/use-cases/build-and-deploy-from-source)
serves static files on port 8080 and needs no writable application
directory. Here it runs as a separate Web Editor Stack on the VPS.
Select the private Registry under **Container Registry** and substitute
your published image reference in `compose.yml`. The sample tag is
illustrative. Use the reviewed digest if the tag can change.

```yaml
services:
  maintenance:
    image: registry.example.com:5000/ops/maintenance:main-a1b2c3d4e5f6
    user: "10001:10001"
    read_only: true
    security_opt:
      - no-new-privileges:true
    cgroup: private
```

The numeric user and read-only filesystem also satisfy the corresponding
**Strict** checks. A different application may need an explicit writable
mount for its data. Save and deploy the Stack, then select **Policy
findings → Run now** on the Platform. Compare the runtime findings with
the last operation once the check finishes.

This Stack publishes no host port. In **Services → Terminal**, select
the maintenance container and check the response inside it.

```sh
wget -q -O - http://127.0.0.1:8080/ | grep 'Schedule revision'
```

The revision should match the approved page. If a reverse proxy on the
Compose network publishes the site, check its external URL separately.

## Applying a stricter rule to one service

The office Swarm runs both Compose-based Swarm Stacks and an independent
**Storefront API** Service. In the office Platform's **Security** tab,
start with **Standard** in **Evaluate** mode and save the policy.
The Swarm Stack CLI cannot apply `no-new-privileges`.
Requiring it across this Platform would block Swarm Stack applies under
**Enforced**. Both Swarm presets leave this rule off.

![Swarm Platform in Evaluate mode with the Standard baseline and Require no-new-privileges off](../../../public/screenshots/platform-protections.png)
![Swarm Platform in Evaluate mode with the Standard baseline and Require no-new-privileges off](../../../public/screenshots/platform-protections-dark.png)

With **Custom access control**, **Workload overrides → Add override**
lets you select the independent **Storefront API** Service and pin
**Require no-new-privileges** to **On**. The comparison shows **Platform
Off** and **Effective On**. Other workloads keep their existing baseline.

![Storefront API with Require no-new-privileges enabled for this Service and other rules inherited](../../../public/screenshots/workload-override.png)
![Storefront API with Require no-new-privileges enabled for this Service and other rules inherited](../../../public/screenshots/workload-override-dark.png)

While the Platform is evaluating, the runtime check shows that the
deployed Service template lacks the setting. Saving an override queues
a check and leaves the running tasks in place.

![Storefront API finding for a missing no-new-privileges setting in its deployed Service template](../../../public/screenshots/runtime-findings.png)
![Storefront API finding for a missing no-new-privileges setting in its deployed Service template](../../../public/screenshots/runtime-findings-dark.png)

For this native Service, enforcement can add the setting on **Apply**
when the manager supports Docker API 1.44 or later and Citadel can verify
support on the eligible Linux nodes running Docker Engine 25 or later.
Review the [Swarm restrictions](/resources/platforms/security#swarm-considerations)
before relying on a placement constraint.

## Moving from observation to enforcement

**Enforced** changes the mode for the entire Platform. Before the switch,
review every affected workload, including any **Unverified** checks.
Saving the policy leaves existing tasks running. With enforcement
enabled, apply the Service, wait for the rollout and run the policy check
again. The missing `no-new-privileges` finding should clear on supported
nodes once Citadel observes the updated template. Verify [task health
and application behavior](/use-cases/operate-docker-swarm#opening-the-sale)
separately after the rollout.

For ongoing review, **Policy findings** shows coverage and the next check.
Citadel schedules the next check 15 minutes after the last complete check
for each managed workload. **Platform Protections Changed** in **History → Activities**
records policy edits.

The host has its own maintenance cycle. On supported Linux hosts with
[PackageKit configured](/operations/host-package-updates), **Host updates**
reports package updates and the built-in security update alert can notify
you. You install patches through the host's package manager. Container
image updates and software vulnerability assessment remain separate work.
