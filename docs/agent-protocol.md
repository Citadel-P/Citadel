# Agent protocol

This is the developer reference for Core/Agent transport, authentication and
Swarm-node restrictions. For image builds and local setup, see
[Agent development](DEVELOPMENT.md#agent-development).

Container statistics carry optional `blockReadBytes` and `blockWriteBytes` counters
in `ContainerStatMessage`. Both Direct and Edge map the same Docker block-device
byte totals. Absent counters stay unknown, including on platforms that do not
report block I/O; they are not interpreted as zero. Core calculates historical
rates and period totals from captured samples, using each container's own baseline.
Core also aggregates node-scoped container counters into Swarm Platform network and disk-I/O
history. Node captures retain their authenticated scope and session fencing;
they do not update the connected manager's CPU, memory, disk-capacity or metadata.

Container statistics also carry optional `memoryActiveCache` (field 9), the
active filesystem-cache component within the existing Docker working set.
Direct and Edge preserve absence; Core does not infer zero or subtract shared
memory from Docker's general `file` counter.

Volume name inventories use the signed or session-scoped Volume List operation with
`names_only`. The Agent applies the requested filters and returns the matching
names without collecting disk usage or container attachments. For batch deletion,
Core requests `dangling=true` once if attachment evidence is incomplete. Each
unverified volume must appear in that response before deletion can proceed.
Existence checks use a named metadata inspection. Only an explicit NotFound
establishes absence.

## Transports

| Transport | Connection | Authentication |
| --- | --- | --- |
| Direct | Core calls the Agent's gRPC listener | Signed requests or mutually authenticated TLS sessions, both scoped to the configured target audience |
| Edge | Agent connects to Core's Edge gRPC listener | Enrollment and persisted session identity |

Both transports expose the same 70 operations. Edge carries commands through
`EdgeAgentService/Connect`, a bidirectional stream from
`citadel.edge.v1.AgentEnvelope` to `citadel.edge.v1.CoreEnvelope`. Its protocol
version is **2**. Command number 0 and unknown command numbers are rejected.

The Agent runs without PostgreSQL. It maps requests onto shared Docker and
external-tool implementations; Core owns persisted resource and user state.

Docker network creation preserves conflicts across Local, Direct and Edge. Direct
uses gRPC `Aborted` for a conflict. Agent runtime errors carry retryability on
Direct and Edge so Core can retry eligible reads. Network creation stays single-shot.

Container log streaming reports a deleted, dead, or removing container as
`NotFound` over both Direct and Edge. Core uses that typed result to retire a
replaced Stack member's log stream while retaining the Stack subscription.
Other log errors retain their typed classification.

Image pulls use `PullImageResponse` on both transports, including progress and
Docker error details. They finish on successful stream completion (Direct) or
command completion (Edge), without the admission/completion receipts used by
image builds. Cancellation releases the pending command; an ambiguous failure
does not automatically replay the pull.

For a Deployment that was intentionally stopped, Core sends `create_only` on
`ApplyWithAdmission`. Direct and Edge create the replacement, verify any requested
private cgroup namespace and return `Created` without issuing Start. Core accepts
that state only for a matching stopped Apply claim with no start error.
On recovery, Core inspects the exact replacement and verifies that it is still
unstarted and has a private cgroup namespace when the deployment or enforced
policy requires one. If inspection is unavailable, recovery retries later.

For a normal Deployment Apply, Direct and Edge inspect the created container after Start,
even when the Start response is lost. They never replay Start. If Docker rejects
the start, `ApplyDeploymentResponse` carries the container ID, the observed state
(including `Created`) and an optional `start_error`. Core masks resolved secrets
before reporting or recording the failure and keeps the ID for the next redeploy.

Remote Host selections use the [Host Compose messages](#host-compose-messages).
They cannot request Core filesystem access or reuse ordinary Stack Apply.
Managed-file and Git transport remain unchanged.

Authenticated Stack requests carry the optional `registry_namespace` field
alongside the registry host. Core and the Agent use matching contracts. The
executor checks resolved Compose images against the requested registry and
namespace before providing Docker credentials. A namespace-restricted login
cannot be used for a Compose build with unverified image dependencies.

Compose Stack apply completion reports the command outcome, including deployment
hooks, on both Direct and Edge. As with Local execution, a successful apply does
not wait for application healthchecks. The final `StackApplyResponse` carries
`stack_status = Healthy` and `exit_code = 0` for a successful operation; container
health is observed separately by Core. Starting or unhealthy containers must not
replace that command outcome. Command failures and interrupted streams still fail
the apply, and successful Compose applies retain their mounted secret files.
An Agent can reject the Stack request before the first response. Core treats
`InvalidArgument` and `Unimplemented` at that point as a failed request and
releases the claim. Any response, including queued Edge output, rules out this
shortcut. Transport loss and timeouts still require recovery.

A validation rejection before rollout ends the stream with `PreflightRejected`
(event 6), a failed status and a nonzero exit code. Core uses this explicit event
to reject the Apply without marking file revisions as mixed. An Enforced policy
denial carries the rule in `policy_rule_json` on the final `CommandCompleted`
event, even when private environment files suppress Docker output. A
`PolicyFinding` alone can be an Evaluate warning followed by an actual rollout.
After Compose or Swarm deployment starts, a failed command or interrupted
connection can leave services on different revisions.
For recognized rollout failures the Agent sends a fixed explanation in a
`SystemMessage` before the final Apply receipt. This also applies when private
environment files suppress command output. The explanation carries no Docker
text, identifiers or file values and does not change the command outcome.
### Host Compose messages

Host sources use separate versioned Stack RPCs on Linux Standalone targets.
An ordinary Platform Agent accepts a connection-bound Direct request over
TLS or a matching authenticated TLS Edge session. For Direct, the Agent
binds each mutation challenge to the authenticated socket that opened it.
Reconnecting with the same enrollment cannot resume that challenge. Build-only and Swarm-node profiles
cannot use these operations. There is no fallback to managed Apply.

Host payload version 4 carries at most one private project mapping for
the selected Platform and daemon. Roots and Discover use only the Agent’s
`CITADEL_STACK_HOST_ROOTS` and reject any supplied mappings.
**PreviewFile** (action 15) also rejects supplied mappings. Core sends
a single absolute Compose path split into directory and relative selection.
The executor validates this project locally and returns file and service
metadata. With `include_compose` it also returns the original selected
YAML from the same validated file reads. An incomplete Compose document
set returns no text. Environment, label, config, secret and bind sources
remain metadata-only in this reply. For a private project, the reply includes a temporary revision
of the selectors and input metadata. Core sends it back with the pending
directory for capture. The candidate stays undiscoverable. After review, a linked
operation carries its verified directory with any exact project mount grants.
The mutation digest covers the directory as well as the plan.
Installation mappings and their grants remain local to the executor.

**ReadInput** (action 16) opens one project-relative input. The executor
rechecks the supplied selection against the pending revision or linked
mapping where present. It parses the selected YAML and verifies the role
and path. A config also requires an exact read-only file grant. Secrets,
directories and unrelated mounts are excluded. The private reply contains
one input of at most 2 MiB of UTF-8 text or a null input when a declared
file is protected or unsuitable for text preview. Core verifies the role
and path before returning any contents. A null input carries no bytes and
becomes a validation message for that tab. Access and identity failures
remain errors.

`ReadHostSource` uses Edge command 135. The action, platform, daemon,
session and request identity must match. Project inspection distinguishes
ordinary review, verification of running effects and administrator mapping
revalidation. Revalidation retains the original directory identity and
private file roles before opening documents. A typed private reply can include
selected file bytes. Never log the payload. `MutateHostStack` uses command
136. A preparation header binds purpose, generation, job, fence, policy
revision, plan digest, permit and expiry. It carries no executable plan.
The same executor consumes its challenge once before save, Apply, rollback
or a supported state command. Inventory is read-only. It returns fresh project
evidence including the Linux boot identity. Losing the connection gives Core
no evidence of a finished command. An execution timeout cannot release the
durable fence. Once an execution permit has been issued, manual resolution
requires its expiry, a verified later boot on the same target and a new
administrator review. Resolution cannot create a confirmed release.
An authenticated, terminal rejection before command launch keeps the
permit consumed. A missing reply suspends the cached ownership projections.
A reconnect invalidates outstanding reviews. Only an independently checked
scan can restore eligible pre-existing IDs after a temporary outage.
Host payloads are limited to 15 MiB inside the 16 MiB Edge envelope.

The private `Recover` read carries the save claim, current link, approved
selection and a required document discriminator. `Selected` indexes a
Compose document in that selection. `Retired` permits only a check of the
displaced copy in the journal. Neither request carries a write candidate.
The executor checks the mapping and project identity and repeats the
observation under the exchange lock. An absent selected file has no
contents or identity. A retired document has no current observation.

A state batch includes the Stack workload admission, approved full IDs, slots,
installed bind evidence and boot identity. The member check returns one
decision per ID in the requested order. Missing or extra IDs block the batch.
Start, Resume and Restart repeat the daemon's storage and workload checks
at the executor. Core compares current rights and policy with the claim
before issuing each permit. Stop and Pause still require the complete
approved set and matching installed mounts.

### Managed Stack admission

Stack admission sends reviewable host access requests separately from operator logs.
Core records the access scope, immutable image and configuration fingerprint.
For Start, Restart and Resume, Core forwards the expiry of a required exception
with the affected container ID. The Local executor and the Agent recheck expiry
after acquiring an execution permit, immediately before sending the Docker command.

For managed Swarm Services, the manager first prepares the create or update.
Core records the admission findings and expected target against the operation.
Only then does it request execution. The Agent rechecks the prepared target
before calling Docker. Changes to advisory findings are reported with the
execution result. Caller authorization denials are reported separately from
policy findings. Recovery reconciles an uncertain reply against inventory.

## Image metadata comparisons

`DistributionInspect` accepts an optional target OS/architecture/variant. With that
field, current Agents read only the matching OCI manifest/config metadata and
return its configuration and manifest digests. Requests without it retain the
existing top-level distribution descriptor behavior. Image inspection identifies
the digest type so Core compares images correctly across Docker image stores.
Checks read metadata only. Missing comparison fields from older Agents yield an
unavailable comparison in Core. Node-local registry checks remain unavailable.

## Central Agent replacement

Core verifies the official Agent image matching its current release before sending
an immutable image reference through authenticated Direct or Edge transport.
`GetAgentUpdateInfo` returns the live container/daemon identity and whether its
installation profile supports replacement. Unsupported or missing update RPCs are
reported as requiring manual update; a version string alone is not capability proof.
`UpdateAgent` is dispatched once and uses a detached helper so stopping the source
does not stop replacement. Admission closes while active mutations and reserved
heavy work drain. Passive container logs and statistics remain available on both
Direct and Edge transports. The source retains its drain before helper creation;
an ambiguous create/start response does not reopen admission.
Standalone `SetAgentUpdateDrain` settlement carries the reviewed source container
and image. An unchanged running source may acknowledge a completed preparation
failure only while its live admission gate retains the matching operation receipt.
The receipt fences duplicate dispatch and survives cleanup retries, but not an Agent
process restart. Active preparation, unknown operations and helper dispatch remain
unsettled; a missing helper is not cancellation evidence.
The replacement checks its operation label and the owned helper's
command, image and successful exit before acknowledging settlement. Missing, pending
or failed helper evidence leaves recovery ownership with Core; it does not permit
redispatch. Exited helpers remain available as evidence across Core restarts until
Core persists verified success. A subsequent `SetAgentUpdateDrain` request with
`resume=true`, `cleanup=true` and the same source/operation identity removes the
stopped source first and helper last, by full container ID, without force or volume
removal. Cleanup checks the live replacement operation label and the retained
containers' identities and stopped state. Both absent is an idempotent cleanup
acknowledgement only on this post-commit path; ordinary settlement still requires
the helper. `AgentUpdateDrainResponse.cleanup_completed` must explicitly acknowledge
removal; an empty/default response cannot establish cleanup. Core persists the
acknowledgement before completing the operation.
Swarm-node sessions reject standalone source identities and cleanup requests.
Edge preflight recognizes the generated `edge-agent` role, handles mode casing
exactly as startup does, and requires effective key/identity files directly inside
a persistent `/app/data` mount (including Edge Build Pool filenames). Unsupported
paths and nested identity mounts require manual updates before any drain.
Standalone socket validation accepts the standard host socket and canonical
`/run/user/<uid>/docker.sock` rootless sockets, bound writable at the Agent's
`/var/run/docker.sock`. The detached helper mounts the inspected source path, never
falls back to another daemon's socket, and verifies the source container/image
before replacement. Custom network endpoints are recreated by network ID with
aliases and gateway priorities; observed addresses, endpoint IDs and generated DNS
names are not copied. Fixed IPAM addresses and legacy links remain unsupported
because the previous container must coexist during handover. The same path serves
Direct and Edge; Swarm self-replacement remains forbidden.
Data, build and script reconciliation remain admitted during drain so authenticated
cleanup can release existing reservations. Their authority and generation checks
still apply; new reservations and workload mutations remain blocked.

Managed Swarm node Agents permit update metadata and `SetAgentUpdateDrain` only;
the manager's existing service rollout replaces their tasks. Drain/resume is fenced
by operation identity, and cancellation before handoff reopens admission. Standalone
self-replacement remains denied for the Swarm profile. Core verifies the new
connection and expected version before marking a target successful.
Manager-only Swarms need no node-Agent image or Service for coverage installation
or repair. Repairing worker coverage still requires the previously approved image.
Core also requires acknowledgement of Swarm admission resume for the saved node
selection. A disconnected node or lost acknowledgement keeps the operation owned
for retry after reconnect. Shutdown preserves dispatched attempts for verification;
it does not turn them into completed failures or cause another replacement.

## Network inventory

Container list summaries include configured Docker network IDs in
`ContainerMessage.networkIds` (23). Core checks those IDs against the Stack's
verified containers, including stopped containers, before operating on a project network.

Network list responses include attached endpoints in the additive shared
`Network.containers` field (17). Local and Agent runtimes derive these from the
container inventory already fetched for usage counts; configured networks without
an endpoint are not reported as attachments. Core filters relationships and endpoint
details by actor permissions. Direct and Edge share this mapping.

For manager inventory, Core requests complete node, service, task, config and
secret lists over Direct and Edge using `max_items = i32::MAX`. Other positive
limits are capped at 500 items by the Agent. Core counts running tasks before
retaining up to 500 task projections. An oversized transport response fails
the refresh so that a partial list cannot be mistaken for resource removal.

Swarm service inventory includes explicit network selections and networks reported
in Docker's service virtual IPs, including ingress, even with zero running tasks.
Local, Direct and Edge use the same mapping; these are service memberships, not
container attachments. Editable/adopted service definitions retain only explicit
network selections. The `network_ids` field carries this observation.

## Deployment profiles

All profiles use the same Agent image. Build Pools do not have a separate transport.

| Profile | Mode / profile setting | Core resource | Listener | Template |
| --- | --- | --- | --- | --- |
| Direct | Default mode | Platform | Direct RPCs and health on `0.0.0.0` | [Direct](../deploy/.env.agent.example) |
| Direct Build Pool | Default mode | BuildAgentPool | Direct RPCs and health on `0.0.0.0` | [Build Pool](../deploy/.env.build-agent.example) |
| Edge | `edge` / `edge-agent` (default) | Platform | Health on loopback only | [Edge](../deploy/.env.edge.example) |
| Edge Build Pool | `edge` / `edge-build-agent` | BuildAgentPool | Health on loopback only | [Edge Build Pool](../deploy/.env.edge-build-agent.example) |
| Swarm-node | `edge` / `swarm-node` | Platform and node identity | Health on loopback only | Injected by Core's node-agent installer |

`CITADEL_AGENT_MODE` selects the transport; `CITADEL_EDGE_AGENT_PROFILE` selects
an Edge profile. Swarm-node credentials cannot enroll as an ordinary Edge Agent.
The default listener port is 9000. `/health` is unsigned process liveness, not
proof of Docker reachability or an established Core session.

## Configuration

Read configuration once at startup. Docker can load the templates with
`--env-file`; the Agent does not load dotenv files implicitly.

| Variable | Default / requirement | Applies to |
| --- | --- | --- |
| CITADEL_AGENT_MODE | case-insensitive `edge` selects Edge; otherwise Direct; whitespace is not trimmed | all |
| CITADEL_AGENT_PORT | 9000 when absent/blank; otherwise integer 1–65535 | all; health listener in Edge |
| CITADEL_AGENT_BUILD_SLOTS | 2; integer 1–64, reserved across build, pushes and cleanup | Direct / ordinary Edge / Edge Build Pool |
| CITADEL_AGENT_SCRIPT_SLOTS | 4; integer 1–64, sharing the host heavy-work budget | Direct / ordinary Edge / Edge Build Pool |
| CITADEL_AGENT_DATA_SLOTS | 2; integer 1–64, retained across data helper phases | Direct / Edge / Swarm-node Edge |
| CITADEL_AGENT_HEAVY_SLOTS | 2; integer 1–64, shared build and data pressure | All Agent modes |
| CITADEL_CORE_PUBLIC_KEY | required base64 Ed25519 + ML-DSA-44 public key | Direct |
| CITADEL_AGENT_ID | required nonzero Platform or Build Pool UUID from the generated setup command | Direct |
| CITADEL_AGENT_TLS_MODE | Disabled; accepts Disabled or Direct after trimming, case-insensitive; reject numeric/unknown values | Direct |
| CITADEL_AGENT_TLS_CERTIFICATE_PATH | required for Direct TLS; reject when TLS disabled | Direct |
| CITADEL_AGENT_TLS_PRIVATE_KEY_PATH | required for Direct TLS; reject when TLS disabled | Direct |
| CITADEL_DIRECT_IDENTITY_FILE | owner-only 32-byte signing seed, requires Direct TLS and enables bound sessions | Direct |
| CITADEL_DIRECT_TARGET_KIND | Platform (default) or BuildAgentPool, scopes the session proof | Direct bound |
| CITADEL_CORE_URL | required absolute HTTP(S) origin; no credentials, nonroot path, query or fragment | Edge |
| CITADEL_EDGE_ENROLLMENT_TOKEN | required to enroll; persisted identity permits reconnection | ordinary Edge / Edge Build Pool |
| CITADEL_EDGE_AGENT_PROFILE | edge-agent; accepts edge-agent, edge-build-agent, swarm-node after trimming, case-insensitive | Edge |
| CITADEL_EDGE_CORE_CA_CERTIFICATE_PATH | optional public PEM CA bundle up to 1 MiB, HTTPS only, additive trust with hostname verification | Edge |
| CITADEL_EDGE_AGENT_KEY_PATH | /app/data/edge-agent.key when unset | Edge |
| CITADEL_EDGE_IDENTITY_PATH | /app/data/edge-agent.identity.json when unset | Edge |
| CITADEL_EDGE_BOOTSTRAP_FILE | required bootstrap file | Swarm-node |
| CITADEL_PLATFORM_ID | required platform identity | Swarm-node |
| CITADEL_SWARM_SERVICE_ID | required service identity | Swarm-node |
| CITADEL_SWARM_TASK_ID | required task identity | Swarm-node |
| CITADEL_SWARM_NODE_ID | required node identity | Swarm-node |
| CITADEL_SWARM_NODE_HOSTNAME | required node hostname | Swarm-node |
| CITADEL_SWARM_CLUSTER_ID | required cluster identity | Swarm-node |
| DOCKER_HOST | unix:///var/run/docker.sock; Unix sockets and TCP/HTTP endpoints are supported by the Linux Agent | all |
| CITADEL_HOST_ROOT | /host; optional host filesystem mount for disk usage | all |
| RUST_LOG | citadel_agent=info; optional tracing filter | all; Rust host diagnostics |

Edge ignores Direct TLS settings and does not require `CITADEL_CORE_PUBLIC_KEY`. Profile,
bootstrap metadata and optional CA inputs are trimmed. Key and identity paths use
defaults only when unset; an explicit empty value is not a default.

The selected Docker endpoint applies to requests, streams, exec and Docker CLI
work. Unsupported transports fail configuration; there is no fallback to another
daemon. The Linux Agent does not support Docker HTTPS endpoints or Windows named
pipes. This is separate from HTTPS support for Core/Agent connections.

## Agent signatures

Core and Agent share [one v3 format](../src/infrastructure/agent-auth/src/signatures.rs).
Both Ed25519 and ML-DSA-44 sign the same bytes. Both signatures must verify.
The raw public key concatenates the Ed25519 key (32 bytes) and ML-DSA-44 key
(1,312 bytes). The signature uses the same order (64 and 2,420 bytes).
Shorter, longer and single-algorithm values are rejected.

Each signer persists one random 32-byte root. HKDF-SHA-256 uses the salt
`citadel-agent-signing-v3` and separate info strings `Ed25519` and `ML-DSA-44`
to derive two 32-byte seeds. Recovery depends on those exact labels.
[The signed messages](../src/infrastructure/agent-auth/src/transcripts.rs)
use separate domain prefixes for Direct and Edge.

## Direct authentication

### Connection-bound policy

Core opts individual Direct Platforms or inbound Build Pools into this policy
in Agent Setup or through `CITADEL_DIRECT_ENROLLMENTS_FILE`. Policies use
a target kind and UUID. PostgreSQL stores the public pin and revision.
Each setup change requires resource Write access and the current revision.
A removed file entry remains revoked after restart. The Direct Agent opts in with
`CITADEL_DIRECT_IDENTITY_FILE` and Direct TLS. See the
[operations guide](content/docs/operations/tls-and-secure-agent-transport.md#connection-bound-direct-sessions)
for setup, rotation and recovery. Each side enforces its policy independently.
There is no automatic negotiation or fallback.

1. Core verifies the certificate chain and hostname or IP. Both ends require a
   full TLS 1.3 handshake with HTTP/2 and X25519MLKEM768. Each derives 32 bytes
   with the TLS exporter label `EXPORTER-Channel-Binding` and empty context.
2. On this socket, Core sends an empty HTTP/2 POST to `/challenge`. The Agent
   issues a single random 32-byte nonce valid for five seconds. Eligible
   sockets have ten seconds after TLS to authenticate. The audience is the
   Platform UUID or `BuildAgentPool/<uuid>` for a pool. Core signs
   [the session transcript](../src/infrastructure/agent-auth/src/transcripts.rs)
   over the audience hash, nonce and local exporter. POST `/proof` carries
   the raw dual signature. These two Direct-only HTTP endpoints have no
   protobuf method or Edge command.
3. The Agent consumes the attempt before reading the proof, verifies it with
   the configured Core public key and signs a separate acceptance covering
   the transcript hash and proof hash. Core checks that signature against
   the independently enrolled Agent key before publishing the sender.
4. Operational RPCs carry the audience hash. The shared gate checks the active
   socket and rejects mixed signature metadata. Opening limits, deadlines,
   update admission, Exec validation and gRPC trailers still apply.
5. The Agent stops admitting work after ten minutes. Core renews on demand
   after 570 seconds and lets existing streams drain. A disconnected sender
   cannot reconnect itself. The next call creates a new connection and proof.
   The transport never resubmits an in-flight call. Key replacement cancels
   affected connections, including those draining. A new Core public key must
   also be installed on each Agent before new proofs can succeed.

Within one registration snapshot Core shares the bound TLS configuration
across clients with the same trust settings. Each connection verifies its
own server name, target audience and Agent identity. Bound Agents issue no
TLS 1.3 resumption tickets and retain no server session cache.

Core shares one dial per target client. Each client admits up to 60 ordinary
openings and reserves four slots for health, build host checks and build or
data reconciliation. The control calls have 64 KiB reserved within the 32 MiB
encoded opening budget. Core accounts for queued calls through response
headers and for opening bytes until HTTP/2 consumes or discards them.
An established response stream does not occupy an opening slot.

Each authenticated connection tracks the peer's HTTP/2 stream limit.
Calls waiting for capacity remain in Core's admission queue. Cancelling a
waiter immediately returns its slot and opening budget. A separate limit of
60 ordinary and four control entries per connection bounds requests already
handed to Hyper. These entries cannot exhaust a replacement connection's
slots. Core releases response capacity when the body ends, even if the
caller keeps the response handle. When the peer's stream limit is reached,
Core closes an idle cached health stream on that connection to make room.
When any RPC renews a connection, Core releases its idle health stream
immediately, even if the next health probe is much later.
Active probes and other live streams keep their capacity until they finish
or are cancelled.

For calls with a deadline, Core deducts handshake and stream-capacity wait
time before handing the request to Hyper and enforces the local deadline
through response trailers. A request that expires while waiting is never
submitted. Network delay and scheduling after handoff can still affect
when the Agent starts its relative timeout. Eligible unary retries share the
same deadline. A local HTTP/2 dispatch cancellation on disconnect can trigger
that existing retry policy. Caller cancellation, remote cancellation and
expired deadlines do not trigger this recovery. Long-lived streams with
opening-only timeouts can continue after
opening. A short jittered delay shares failed dials across waiters.
HTTP 429 during authentication reports capacity exhaustion, and server
errors report unavailability. Proof rejection remains an authentication
error. Health streams stay tied to the physical connection and are
discarded on renewal, cancellation or credential changes.

### Signed requests (default)

The Agent pins the standard Base64 encoding of the complete public key.
Core sends binary gRPC metadata with an 8-byte timestamp, 16-byte nonce,
32-byte audience hash, 32-byte body hash and 2,484-byte `x-signature-bin`.

The Agent accepts a timestamp skew of ±60 seconds. Replay protection is atomic,
retains nonces through the last accepted timestamp second, and is capped at
65,536 entries. A full cache rejects new requests rather than evicting a nonce
that could still be replayed. Expiry buckets use the signed timestamp, so an
out-of-order request cannot shorten another nonce’s lifetime. A lookup removes
only expired buckets.

When a Platform registry refresh builds multiple Direct HTTPS clients, Core
loads the native trust roots once for that batch. Each new channel applies
its own endpoint name and the configured private CA. Existing channels keep
their original trust configuration. Restart Core to pick up changed roots on
all connections. No verification result is shared across targets.

The Direct listener admits eight openings at once. Up to 16 more can wait
for 500 ms before the Agent returns `ResourceExhausted`. Waiting counts
toward both the opening limit of ten seconds and any shorter RPC deadline.
The permit covers opening authentication only.

For signed Direct Platform health, Core signs the opening of a bidirectional
`StreamHealth` RPC. Each request triggers a fresh Docker health check.
Core keeps one probe outstanding per registered client and discards the
stream if a probe fails or is cancelled. A successful signing key replacement
changes the in-memory identity shared by client clones. Core discards late
health replies from the previous identity and signs a new stream opening.
A failed replacement leaves the current identity intact. The Agent ends a
stream after 60 probes or 15 seconds without a request. The next probe opens a fresh
stream. Core retains its five-second cadence, two-second probe timeout,
two successes for recovery and three failures for loss of health.

For interactive Exec, the first signed message must be `Open` and arrive within
10 seconds. Authentication completes before Docker execution. Preserve the
verified message when handing the stream to the handler; resize-first input
must not bypass authentication.

Implementation: [direct/auth.rs](../src/agent/src/direct/auth.rs).

For both Direct and Edge inventory, Core treats an empty `systemRole` as
an absent role. The `isSystem` flag and any nonempty role independently
restrict terminal access to administrators. Opening a terminal on an
ordinary container still requires the relevant permission and live
inspection. Host Stack permissions apply only to verified members.

Interactive terminal execution shares Docker process ownership with Local Core:
the Docker adapter records the terminal's container-namespace PID and start time,
and cleans up that process session on disconnect, cancellation or idle expiry.
An idle terminal has no input or output for 15 minutes; resize does not count as
activity. Cleanup remains tracked during shutdown and never stops the application
container. This does not change the signed Exec messages, operation numbers, or
Swarm-node allowlists. It requires `/bin/sh`, `sleep`, and Linux procfs in the target image.

Non-interactive `ExecBinary` uses the same identity-checked process-session cleanup
on cancellation, stream drop and shutdown. It preserves binary stdout/stderr,
exit status, environment, working directory and the execution user. A private
startup record is removed before forwarding output. It also requires `/bin/sh`, `sleep`,
and readable Linux procfs in the target image; no extra privileges are granted.
Binary commands retain their caller's operation deadline rather than the terminal
inactivity timeout. Helper-container removal remains a separate cleanup layer.
A launcher waits for identity-checked approval before running the requested
command. If startup times out or its response is lost, an unapproved launcher
terminates itself after 10 seconds. Approval failures after identity is known
use the normal cleanup path. Descendant identities are collected before signals
are sent, so a parent exiting during cleanup does not abandon the remaining
captured children. Docker outages can still prevent cleanup of an approved
command.

## Edge lifecycle and limits

Edge protocol 3 requires a challenge on both enrollment and reconnect. The
Agent signs `citadel-edge-v3\0 || timestamp_le || nonce || SHA256(opening)`
with both keys. The opening is the Prost encoding of the first `AgentEnvelope`
including its envelope ID and either `EnrollmentRequest` or `AgentHello`.
Both messages are map-free. Core checks the echoed 8-byte timestamp and fresh
32-byte nonce, then verifies both signatures.

- Enrollment requires a one-use token or node bootstrap. Core verifies the
  proof against the submitted key before consuming the token or writing a
  binding. The fingerprint is SHA-256 of all 1,344 public key bytes.
- Reconnect requires the stored protocol, fingerprint, public key and target
  identity to agree. Core verifies the proof against the enrolled key before
  replacing any active session. The Agent reuses the fingerprint verified
  against its private key at startup. A reconnect skips replacing an unchanged
  identity file when the stored bytes still match and Unix permissions are
  private. Missing files and relaxed permissions trigger atomic replacement.

Ordinary Edge and Edge Build Pool enroll once and persist a private key and
identity file. Keep both files across restarts. Corrupt state fails startup and
is left untouched. A rejected reconnect preserves ordinary identity and key
state, even if the spent token is still configured. A changed enrollment-token
fingerprint at startup resets that state. If the first acceptance is lost, the
same key can finish the pending enrollment with a fresh proof and a valid
token. For a pending ordinary binding, authorized issuance replaces the
token hash and expiry on the original enrollment under a binding row lock.
This serializes with the first heartbeat. Core matches the enrollment, target,
daemon and profile and returns the original Agent ID. A Swarm node can also finish a
pending enrollment using its original key, a live cluster bootstrap and
the same node and daemon. Core checks the current task with the manager
again. The first authenticated heartbeat or signed reconnect records
enrollment completion in the same database write and ends the retry window.

Core routes commands to a replacement session only after its connection
transaction commits. Acceptance has a ten-second timeout. An ordinary
reconnect locks its own Platform or Build Pool. A Platform daemon claim
requires the registration lock and a fresh ownership check.

A Swarm node with a changed bootstrap includes its SHA-256 digest in the signed
Hello. Only a proven revoked identity with matching node, daemon, cluster and
current installation, a valid replacement bootstrap and no active replacement
can receive a repair response. Core echoes the digest in the typed rejection
field. The Agent checks it against both the opening and the current mount
before replacing its identity. Ordinary rejections leave the identity intact.

HTTPS validates trusted roots and Core's hostname. An optional CA file adds
trust without disabling verification. Core's URL must target its Edge gRPC
listener and be reachable from the Agent host.

| Limit | Value |
| --- | --- |
| First two inbound gRPC messages | 64 KiB each, uncompressed, checked at the frame header before decoding |
| Envelope payload | 16 MiB |
| Active commands per session | 16 |
| Input queue per command | 256 messages, with a separate byte bound |
| Outgoing queue | 512 messages |
| Heartbeat interval | 30 seconds |
| HTTP/2 keepalive | 30 seconds, with a 10-second timeout |
| Reconnect backoff | Starts at 1 second; base delay caps at 60 seconds, with jitter |

Commands have deadlines and cancellation. Disconnect or shutdown cancels work
owned by the session. SIGTERM and Ctrl+C stop listeners and outbound work with
a ten-second shutdown limit. These limits are implementation constants, not
additional deployment settings.

Core's inventory and statistics monitoring uses one-hour command deadlines and
renews its observation cycle after 55 minutes on the same authenticated session.
Renewal cancels the old observation commands, invalidates cached container health,
and bootstraps inventory through the existing reconciliation path to cover the
stream gap. Expected renewal is not reported as an interrupted synchronization;
command failures before renewal still propagate to the supervisor.

Core accounts for outbound Edge requests separately from incoming output backlog.
The shared transfer allowance is 32 MiB across all sessions, charging twice the
payload size to cover the raw request and its encoded copy. Queued frames retain
their allowance even if the caller cancels; the allowance ends when the transport
consumes the frame, rather than when remote execution finishes. HTTP/2 transport
buffers are additionally governed by transport flow control. The output queue has
a separate shared 32 MiB allowance, including frame overhead. These are transport
bounds, not limits on total process memory or workload execution capacity.
Health, build-capacity, cleanup and container-inspection requests use a separate
shared 1 MiB request allowance (64 KiB per request), with two command slots per
session reserved for those operations. A build refused by Core's local transfer
or command budget before enqueueing stays queued with backoff. Remote generic
resource-exhaustion errors never authorize replay.

The Agent shares its runtime mutation permits and sample cache across Edge
commands and replacement sessions. Each command still has independent
cancellation. Build contexts move into the Docker subprocess input without a
second archive copy, and raw Edge protobuf input is dropped after decoding.
Core forwards bounded, redacted build progress and retains only a digest summary,
rather than a second complete build transcript.

Build and Push carry Core's run UUID and durable attempt UUID. Build also
declares whether its tags will be pushed. One Agent-lifetime admission ledger
reserves a slot for the build and the ordered push plan; duplicate active runs,
attempts, phases and unrelated pushes are rejected before execution. The
`CITADEL_AGENT_BUILD_SLOTS` limit defaults to two and is independent of transport
and ordinary mutation permits. CheckBuildHost reports capacity, occupied and
uncertain attempts, the Docker daemon ID and this process's admission authority
UUID. These authenticated identities are distinct from Platform/Pool aliases.

Before dispatch, Core can defer contention without execution side effects. Once
dispatched, only a standalone `BUILD_ADMISSION_CAPACITY_BUSY_NOT_STARTED` or
`BUILD_ADMISSION_FENCED_NOT_STARTED` response to Build permits Core to defer the attempt. Accepted/progress frames, a refused push,
generic gRPC errors and streams without a completion receipt never authorize
replay. Deferral transactionally preserves the commit and original queue time,
adds 5–15 seconds of backoff, and fails capacity waiting after 24 hours. Actual
wakeup also depends on the existing worker polling interval.

Successful attempts release their slots after the final push and confirmed local
session cleanup. Validation, registry-login and subprocess-spawn failures that prove the build or
push never started also release their slots after confirmed temporary-file cleanup.
Cleanup failures and uncertain failed, timed-out or dropped operations retain occupancy;
an elapsed timeout or disconnected session does not prove daemon work stopped.
Health and capacity inspection remain available when all build slots are held.
Pool health includes Core reservation counts alongside the Agent's live occupancy,
including cleanup-pending holds and a changed Agent authority.

Core also persists a reservation keyed by Docker daemon ID and attempt UUID
before dispatching a remote build. Platform and Pool aliases share this account.
While reservations exist, a different Agent process authority cannot take over
that daemon. Successful completion and verified pre-start deferral release only
the owned reservation in the same transaction as the run-state change. Other
failures and startup recovery retain it, with `build.cleanup_pending` on the run.
Retention cannot delete a run with unresolved occupancy, and the same Project
cannot claim replacement work even if its configured target changes to a Local
platform. The shared claim transaction enforces this before source preparation.

The Agent's in-memory ledger survives connection replacement, not process restart;
Core's reservations survive both. Restart is never cleanup evidence.
Build requests include the advertised authority and admission generation; pushes
retain the authority. `ReconcileBuild` requires the same authority and Docker
daemon identity. It confirms cleanup only for absent attempts or completed builds
waiting for their next push. It advances an admission fence before releasing that
state, rejecting delayed build/push requests without interrupting other admitted
work. Duplicate cleanup checks are idempotent. Active and uncertain attempts do
not produce cleanup receipts; a changed authority is rejected.

After a remote execution error, Core makes a bounded cleanup check. Confirmed
cleanup is stored with the attempt and a system log entry; capacity remains held
until the terminal result commits. Startup recovery can release an attempt with
that durable receipt without changing its Interrupted outcome. Lost receipts and
unreachable Agents remain held. A supervised Core worker revisits terminal
reservations in batches of 16, pausing 30 seconds between batches. Each Agent check
has a five-second bound; unavailable Agents do not block later pages. It uses the
run's original resource and recorded daemon/authority/generation. Confirmed cleanup
is persisted with a system log and capacity release in one transaction, preserving
the run's terminal outcome. Previously saved receipts require no new Agent call.
Active/uncertain work and changed Agent authorities remain reserved automatically.
Human administrators can resolve a terminal reservation from the build run sheet
with cleanup notes and explicit acknowledgment that the old build and pushes stopped.
They must stop any remaining work, then restart the original Agent. A five-second
`CheckBuildHost` check requires the original Docker daemon and a different, nonempty
admission authority; restart fences old admission requests but is not cleanup evidence.
Core rechecks current human administrator access inside the release transaction and
records `BuildRunCleanupResolved` plus a system run log. No Agent cleanup receipt is
fabricated, and the original outcome/time stay unchanged. Concurrent or stale resolutions
cannot release another attempt. Offline, removed or different-daemon targets remain
held until the original target is available. Core-local builds use the same durable
account with the Core process as authority. Backup/data operations have separate
item reservations sharing the daemon heavy-work budget; uncertain data cleanup
requires the recovery procedure described in the backup documentation.

Implementation: [edge/](../src/agent/src/edge/).

## Swarm-node restrictions and capabilities

Ordinary Edge and Edge Build Pool use the full command dispatcher. Swarm-node
uses an explicit allowlist and validates the configured node identity before
Docker calls. The operation table below distinguishes:

- **allowed**: available to the restricted profile, subject to request validation;
- **denied**: unavailable to Swarm-node Agents;
- **helper-only**: only validated Citadel helper containers and commands;
- **restore-only**: only owned backup-restore volumes, with safe removal checks.

Helper requests validate ownership, image, mounts, privileges and exact commands.
Binary exec inspects the helper and executes by immutable container ID. Restore
volume deletion checks for container references, including stopped containers.
Inspection checks normalize Docker's default bridge network and omitted false
mount flags; they still require read-only backup sources and isolated host-path
probes. Named-volume restores mount the destination at `/target/source` or
`/target/data`, matching the validated snapshot root, and restore the complete
snapshot into `/target`. This preserves the volume root's numeric ownership and
permissions. These child mount paths are not allowed for bind-mount helpers.

Bind-mount backups use separately validated helper mounts and exact shared shell
templates for path probes, backup and restore. Host-root probes have no repository
credentials, a read-only root filesystem and no network. They can only validate
existing paths without symlink components. They cannot execute Restic. Docker
chooses propagation for the read-only `/` probe because it includes the daemon
data directory. Agent data helpers use `rprivate` for the selected validated
host path with nested mounts disabled.
Arbitrary shell commands, script changes, unsafe paths, credential-environment
injection and mismatched backup/restore mount directions are rejected.

For S3 backup connectivity checks, the Swarm-node Agent allows only the exact
`restic cat config` command on a validated backup helper with no mounts. The
normal S3 environment restrictions apply. Core discards the configuration output.

For backup retention, Core and the Swarm-node Agent share the exact Restic
command check in [backup.rs](../src/infrastructure/docker/src/backup.rs).
Only policy-scoped retention can exceed the usual 256 binary execution arguments.
It accepts one run tag per protected run, up to the policy limit of 1,000.
The timestamp fallback is allowed only when the policy keeps more runs than
the number of supplied run tags. The Agent still checks the helper, repository
and environment.

Current-data workload copying uses a separate exact helper shape: two distinct
plain local named volumes, read-only `/source` and an owned writable `/target/source`,
network mode `none`, bounded lifetime and resource limits. Binary exec accepts
only the shared temporary-snapshot/restore script and its two fixed-purpose
Restic environment entries. The repository stays inside the helper. The guard
rechecks source content access and matches the destination restore-owner receipt
to the helper's copy-job ID before creation and execution. No general shell or
volume-management permissions are added to the restricted profile.

Capability advertisements are discovery hints, not authorization. Ordinary Edge
and Edge Build Pool advertise the same capabilities. Swarm-node advertises a
smaller set; guarded restore-volume operations are intentionally available without
advertising general volume creation/deletion.

The current strings live in [edge/observation.rs](../src/agent/src/edge/observation.rs).
Policy and helper guards live in [edge/swarm_policy.rs](../src/agent/src/edge/swarm_policy.rs)
and [edge/swarm_guard.rs](../src/agent/src/edge/swarm_guard.rs).

## Verification

Run the contract and configuration checks from the repository root:

```bash
cargo test --locked -p citadel-contracts
cargo test --locked -p citadel-agent --test configuration
cargo test --locked -p citadel-agent --lib
```

Contract tests compare the operation table with compiled protobuf descriptors:
RPC names, message types, streaming shape, Edge command numbers and completeness.
They also check environment-template coverage. Agent unit tests compare the
Swarm-node policy with every operation row.

Registration and unit tests do not establish live interoperability. Use the
[Agent image, compatibility and acceptance runners](DEVELOPMENT.md#agent-development)
for packaged runtime behavior with the current Core and Agent images.

When changing the protocol, update protobufs, mappings, this inventory and affected
tests together. Preserve existing field numbers and command numbers unless making
an explicitly coordinated protocol change.

## Operation reference

The protobuf sources are authoritative:
[src/infrastructure/contracts/proto/](../src/infrastructure/contracts/proto/).
Direct handlers live in [src/agent/src/direct/](../src/agent/src/direct/).
Runtime reference paths below are relative to `src/infrastructure/docker/src/`.
References prefixed with `agent/` identify Agent handlers under `src/agent/src/`.
Direct-only RPCs have no Edge command number or Swarm-node policy. Edge Agents
use `PLATFORM_CHECK_HEALTH` for individual health checks.

The final column identifies the behavior checks that apply. Every operation also
requires G0 and G1; Swarm-node operations additionally require G8.

- **G0 — Docker endpoint:** use the configured endpoint for HTTP, streams, exec and CLI work; reject unsupported transports and never fall back to another daemon.
- **G1 — Agent boundaries:** preserve protobuf presence, defaults and complete responses; enforce authentication, deadlines, cancellation and error translation.
- **G2 — Lists and filters:** preserve request filters, limits, Swarm scope, empty lists and volume warnings/usage.
- **G3 — Exec:** preserve binary framing, TTY, environment, user, resize, half-close and exit status; bound input and output.
- **G4 — Streams and sampling:** honor sampling intervals, bounded queues, cancellation and stream completion; propagate failure without reporting success.
- **G5 — Images/builds:** validate context paths and build options; isolate credentials, redact output and support independent build/push operations.
- **G6 — Apply:** execute deployment and stack operations without a database; preserve resource settings, registry auth, secret files, progress and cleanup.
- **G7 — Swarm mutations:** enforce version concurrency, labels, restart updates and managed/system-service constraints.
- **G8 — Swarm-node guards:** enforce the allowlist before Docker calls; validate helper ownership, images, privileges, mounts and commands; remove only unused owned restore volumes.

<!-- operations -->
| RPC | Request | Response | Stream | Edge command | Number | Swarm | Runtime reference | Checks |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| citadel.scripts.v1.ScriptService/CheckHost | google.protobuf.Empty | citadel.scripts.v1.ScriptHost | unary | SCRIPT_CHECK_HOST | 120 | denied | ../../../agent/src/direct/scripts.rs:check_host | G1 |
| citadel.scripts.v1.ScriptService/Run | citadel.scripts.v1.ScriptRequest | citadel.scripts.v1.ScriptEvent | server | SCRIPT_RUN | 121 | denied | ../../../agent/src/direct/scripts.rs:run | G1 |
| citadel.scripts.v1.ScriptService/Reconcile | citadel.scripts.v1.ScriptAttempt | citadel.scripts.v1.ScriptCleanup | unary | SCRIPT_RECONCILE | 122 | denied | ../../../agent/src/direct/scripts.rs:reconcile | G1 |
| citadel.containers.v1.ContainerService/List | citadel.containers.v1.ListContainersRequest | citadel.containers.v1.ListContainersResponse | unary | CONTAINER_LIST | 10 | allowed | client/finite.rs:list_container_models | G2 |
| citadel.containers.v1.ContainerService/Start | citadel.containers.v1.ContainerIds | google.protobuf.Empty | unary | CONTAINER_START | 14 | allowed | client/finite.rs:start_container | G1 |
| citadel.containers.v1.ContainerService/Stop | citadel.containers.v1.ContainerIds | google.protobuf.Empty | unary | CONTAINER_STOP | 15 | allowed | client/finite.rs:change_container_state | G1 |
| citadel.containers.v1.ContainerService/Pause | citadel.containers.v1.ContainerIds | google.protobuf.Empty | unary | CONTAINER_PAUSE | 16 | allowed | client/finite.rs:change_container_state | G1 |
| citadel.containers.v1.ContainerService/Unpause | citadel.containers.v1.ContainerIds | google.protobuf.Empty | unary | CONTAINER_UNPAUSE | 17 | allowed | client/finite.rs:change_container_state | G1 |
| citadel.containers.v1.ContainerService/Restart | citadel.containers.v1.ContainerIds | google.protobuf.Empty | unary | CONTAINER_RESTART | 18 | allowed | client/finite.rs:change_container_state | G1 |
| citadel.containers.v1.ContainerService/Delete | citadel.containers.v1.DeleteContainerRequest | google.protobuf.Empty | unary | CONTAINER_DELETE | 19 | allowed | client/finite.rs:delete_container_with_options | G1 |
| citadel.containers.v1.ContainerService/CheckAdmission | citadel.containers.v1.CheckAdmissionRequest | citadel.containers.v1.CheckAdmissionResponse | unary | CONTAINER_CHECK_ADMISSION | 128 | allowed | containers/admission.rs:check_container_admission_batch | G1 |
| citadel.containers.v1.ContainerService/ObservePolicy | citadel.shared_models.v1.WorkloadObservationRequest | citadel.shared_models.v1.WorkloadObservation | unary | CONTAINER_OBSERVE_POLICY | 133 | allowed | policy_observation.rs:observe_container_policy | G1 |
| citadel.swarm.v1.SwarmService/ObservePolicy | citadel.shared_models.v1.WorkloadObservationRequest | citadel.shared_models.v1.WorkloadObservation | unary | SWARM_OBSERVE_POLICY | 134 | denied | policy_observation.rs:observe_service_policy | G1 |
| citadel.containers.v1.ContainerService/Inspect | citadel.containers.v1.InspectContainerRequest | citadel.shared_models.v1.InspectContainerResponse | unary | CONTAINER_INSPECT | 12 | allowed | client/transport/mod.rs:inspect_container_document | G1 |
| citadel.containers.v1.ContainerService/Create | citadel.containers.v1.CreateContainerRequest | citadel.containers.v1.CreateContainerResponse | unary | CONTAINER_CREATE | 13 | helper-only | client/finite.rs:create_container | G1 |
| citadel.containers.v1.ContainerService/Exec | citadel.containers.v1.ExecClientMessage | citadel.containers.v1.ExecServerMessage | bidi | CONTAINER_EXEC | 22 | allowed | client/transport/terminal/mod.rs:execute_terminal | G3 |
| citadel.containers.v1.ContainerService/ExecBinary | citadel.containers.v1.ExecBinaryRequest | citadel.containers.v1.ExecServerMessage | server | CONTAINER_EXEC_BINARY | 23 | helper-only | client/transport/binary_exec.rs:execute_binary | G3 |
| citadel.containers.v1.ContainerService/StreamContainerLogs | citadel.containers.v1.ContainerLogRequest | citadel.containers.v1.ContainerLogResponse | server | CONTAINER_LOGS_STREAM | 11 | allowed | client/transport/mod.rs:open_logs | G4 |
| citadel.containers.v1.ContainerService/StreamContainersStats | citadel.containers.v1.StreamContainersStatsRequest | citadel.containers.v1.ContainersStatsResponse | server | CONTAINERS_STATS_STREAM | 21 | allowed | client/local_sampler.rs:sample | G4 |
| citadel.containers.v1.ContainerService/StreamContainerStats | citadel.containers.v1.StreamContainerStatsRequest | citadel.shared_models.v1.ContainerMessage | server | CONTAINER_STATS_STREAM | 20 | allowed | client/transport/mod.rs:container_stats | G4 |
| citadel.deployments.v1.DeploymentService/VerifyDeploymentAdmission | citadel.deployments.v1.VerifyDeploymentAdmissionRequest | google.protobuf.Empty | unary | DEPLOYMENT_VERIFY_ADMISSION | 130 | denied | client/volume_content_policy.rs:verify_workload_binds | G6 |
| citadel.deployments.v1.DeploymentService/ApplyWithAdmission | citadel.deployments.v1.ApplyDeploymentRequest | citadel.deployments.v1.ApplyDeploymentResponse | unary | DEPLOYMENT_APPLY_WITH_ADMISSION | 129 | denied | client/deployments.rs:apply_container_config | G6 |
| citadel.images.v1.ImageService/Get | citadel.images.v1.GetImageRequest | citadel.shared_models.v1.ImageReply | unary | IMAGE_GET | 30 | denied | client/finite.rs:list_images | G1 |
| citadel.images.v1.ImageService/List | citadel.images.v1.ListImagesRequest | citadel.shared_models.v1.ListImageResponse | unary | IMAGE_LIST | 31 | allowed | client/finite.rs:list_images | G1 |
| citadel.images.v1.ImageService/Delete | citadel.images.v1.DeleteImageRequest | citadel.images.v1.DeleteImageResponse | unary | IMAGE_DELETE | 33 | denied | client/finite.rs:delete_image | G1 |
| citadel.images.v1.ImageService/Inspect | citadel.images.v1.InspectImageRequest | citadel.images.v1.InspectImageResponse | unary | IMAGE_INSPECT | 32 | allowed | client/finite.rs:inspect_image | G1 |
| citadel.images.v1.ImageService/History | citadel.images.v1.HistoryImageRequest | citadel.images.v1.HistoryImageResponse | unary | IMAGE_HISTORY | 34 | denied | client/finite.rs:image_history | G1 |
| citadel.images.v1.ImageService/GetExposedPorts | citadel.images.v1.GetExposedPortsRequest | citadel.images.v1.GetExposedPortsResponse | unary | IMAGE_EXPOSED_PORTS | 35 | denied | client/finite.rs:inspect_image | G1 |
| citadel.images.v1.ImageService/DistributionInspect | citadel.images.v1.DistributionInspectRequest | citadel.images.v1.DistributionInspectResponse | unary | IMAGE_DISTRIBUTION_INSPECT | 36 | denied | client/finite.rs:distribution_inspect_authenticated | G1 |
| citadel.images.v1.ImageService/CheckBuildHost | google.protobuf.Empty | citadel.images.v1.CheckBuildHostResponse | unary | IMAGE_CHECK_BUILD_HOST | 40 | allowed | client/transport/mod.rs:version | G5 |
| citadel.images.v1.ImageService/ReconcileBuild | citadel.images.v1.ReconcileBuildRequest | citadel.images.v1.ReconcileBuildResponse | unary | IMAGE_RECONCILE_BUILD | 41 | denied | client/mod.rs:reconcile_build | G5 |
| citadel.images.v1.ImageService/ReserveData | citadel.images.v1.DataOperationRequest | citadel.images.v1.DataAdmissionResponse | unary | IMAGE_RESERVE_DATA | 42 | allowed | client/mod.rs:reserve_data | G5 |
| citadel.images.v1.ImageService/ReconcileData | citadel.images.v1.DataOperationRequest | citadel.images.v1.ReconcileBuildResponse | unary | IMAGE_RECONCILE_DATA | 43 | allowed | client/mod.rs:reconcile_data | G5 |
| citadel.images.v1.ImageService/Pull | citadel.images.v1.PullImageRequest | citadel.images.v1.PullImageResponse | server | IMAGE_PULL_STREAM | 37 | denied | client/transport/mod.rs:pull_image_with_options | G5 |
| citadel.images.v1.ImageService/Build | citadel.images.v1.BuildImageRequest | citadel.images.v1.ImageBuildResponse | server | IMAGE_BUILD_STREAM | 38 | denied | builds/runtime.rs:build | G5 |
| citadel.images.v1.ImageService/Push | citadel.images.v1.PushImageRequest | citadel.images.v1.ImageBuildResponse | server | IMAGE_PUSH_STREAM | 39 | denied | builds/runtime.rs:push | G5 |
| citadel.networks.v1.NetworkService/List | citadel.networks.v1.ListNetworksRequest | citadel.networks.v1.ListNetworksResponse | unary | NETWORK_LIST | 60 | allowed | client/finite.rs:list_networks_filtered | G2 |
| citadel.networks.v1.NetworkService/Create | citadel.networks.v1.CreateNetworkRequest | citadel.networks.v1.CreateNetworkResponse | unary | NETWORK_CREATE | 62 | denied | client/finite.rs:create_network | G1 |
| citadel.networks.v1.NetworkService/Delete | citadel.networks.v1.DeleteNetworkRequest | citadel.networks.v1.DeleteNetworkResponse | unary | NETWORK_DELETE | 63 | denied | client/finite.rs:delete_network | G1 |
| citadel.networks.v1.NetworkService/Inspect | citadel.networks.v1.InspectNetworkRequest | citadel.networks.v1.InspectNetworkResponse | unary | NETWORK_INSPECT | 61 | allowed | client/finite.rs:inspect_network | G1 |
| citadel.platforms.v1.PlatformService/GetAgentUpdateInfo | google.protobuf.Empty | citadel.platforms.v1.AgentUpdateInfo | unary | PLATFORM_AGENT_UPDATE_INFO | 6 | allowed | agent/direct/updates/runtime.rs:agent_update_info | G1 |
| citadel.platforms.v1.PlatformService/UpdateAgent | citadel.platforms.v1.UpdateAgentRequest | citadel.platforms.v1.UpdateAgentResponse | unary | PLATFORM_UPDATE_AGENT | 7 | denied | agent/direct/updates/runtime.rs:start_agent_update | G1 |
| citadel.platforms.v1.PlatformService/SetAgentUpdateDrain | citadel.platforms.v1.AgentUpdateDrainRequest | citadel.platforms.v1.AgentUpdateDrainResponse | unary | PLATFORM_AGENT_UPDATE_DRAIN | 8 | allowed | agent/direct/updates/runtime.rs:drain_agent_update | G1 |
| citadel.platforms.v1.PlatformService/GetPlatformInfo | google.protobuf.Empty | citadel.shared_models.v1.PlatformInfoResponse | unary | PLATFORM_GET_INFO | 2 | allowed | client/finite.rs:info | G1 |
| citadel.platforms.v1.PlatformService/RefreshHostUpdates | google.protobuf.Empty | google.protobuf.Empty | unary | PLATFORM_REFRESH_HOST_UPDATES | 123 | allowed | packagekit.rs:request_host_update_check | G1 |
| citadel.platforms.v1.PlatformService/CheckHealth | google.protobuf.Empty | citadel.platforms.v1.CheckHealthResponse | unary | PLATFORM_CHECK_HEALTH | 1 | allowed | client/transport/mod.rs:ping | G1 |
| citadel.platforms.v1.PlatformService/StreamHealth | google.protobuf.Empty | citadel.platforms.v1.CheckHealthResponse | bidi | Direct only | — | — | agent/direct/platforms/mod.rs:stream_health | G4 |
| citadel.platforms.v1.PlatformService/Prune | citadel.platforms.v1.PruneRequest | citadel.platforms.v1.PruneResponse | unary | PLATFORM_PRUNE | 5 | denied | client/finite.rs:prune_resources | G1 |
| citadel.platforms.v1.PlatformService/StreamPlatformStats | citadel.platforms.v1.PlatformStatsRequest | citadel.platforms.v1.PlatformStatsResponse | server | PLATFORM_STATS_STREAM | 3 | allowed | client/local_sampler.rs:sample | G4 |
| citadel.platforms.v1.PlatformService/StreamDaemonEvent | google.protobuf.Empty | citadel.platforms.v1.DaemonEventResponse | server | PLATFORM_DAEMON_EVENTS_STREAM | 4 | allowed | client/transport/mod.rs:events | G4 |
| citadel.stacks.v1.StackService/ReadHostSource | citadel.stacks.v1.HostSourceRequest | citadel.stacks.v1.HostSourceResponse | unary | STACK_READ_HOST_SOURCE | 135 | denied | stacks/host_sources/executor.rs:read | G6 |
| citadel.stacks.v1.StackService/MutateHostStack | citadel.stacks.v1.HostMutationRequest | citadel.stacks.v1.HostMutationResponse | unary | STACK_MUTATE_HOST_STACK | 136 | denied | stacks/host_sources/executor.rs:mutate | G6 |
| citadel.stacks.v1.StackService/ApplyWithAdmission | citadel.stacks.v1.StackApplyRequest | citadel.stacks.v1.StackApplyResponse | server | STACK_APPLY_WITH_ADMISSION_STREAM | 125 | denied | stacks/mod.rs:apply | G6 |
| citadel.swarm.v1.SwarmService/ListNodes | citadel.swarm.v1.ListSwarmNodesRequest | citadel.swarm.v1.ListSwarmNodesResponse | unary | SWARM_NODE_LIST | 90 | denied | client/finite.rs:list_swarm_nodes_filtered | G2 |
| citadel.swarm.v1.SwarmService/InspectNode | citadel.swarm.v1.InspectSwarmNodeRequest | citadel.swarm.v1.SwarmNodeMessage | unary | SWARM_NODE_INSPECT | 91 | denied | client/finite.rs:inspect_swarm_node | G1 |
| citadel.swarm.v1.SwarmService/UpdateNode | citadel.swarm.v1.UpdateSwarmNodeRequest | google.protobuf.Empty | unary | SWARM_NODE_UPDATE | 115 | denied | client/finite.rs:update_swarm_node | G7 |
| citadel.swarm.v1.SwarmService/ListServices | citadel.swarm.v1.ListSwarmServicesRequest | citadel.swarm.v1.ListSwarmServicesResponse | unary | SWARM_SERVICE_LIST | 92 | denied | client/finite.rs:list_swarm_services_filtered | G2 |
| citadel.swarm.v1.SwarmService/InspectService | citadel.swarm.v1.InspectSwarmServiceRequest | citadel.swarm.v1.SwarmServiceMessage | unary | SWARM_SERVICE_INSPECT | 93 | denied | client/finite.rs:inspect_swarm_service | G1 |
| citadel.swarm.v1.SwarmService/PrepareOrCreateService | citadel.swarm.v1.CreateManagedSwarmServiceRequest | citadel.swarm.v1.SwarmServiceMutationResponse | unary | SWARM_SERVICE_PREPARE_OR_CREATE | 131 | denied | client/finite.rs:create_swarm_service | G7 |
| citadel.swarm.v1.SwarmService/PrepareOrUpdateService | citadel.swarm.v1.UpdateManagedSwarmServiceRequest | citadel.swarm.v1.SwarmServiceMutationResponse | unary | SWARM_SERVICE_PREPARE_OR_UPDATE | 132 | denied | client/finite.rs:update_swarm_service | G7 |
| citadel.swarm.v1.SwarmService/RestartService | citadel.swarm.v1.RestartSwarmServiceRequest | google.protobuf.Empty | unary | SWARM_SERVICE_RESTART | 114 | denied | client/finite.rs:update_swarm_service | G7 |
| citadel.swarm.v1.SwarmService/DeleteService | citadel.swarm.v1.DeleteManagedSwarmServiceRequest | google.protobuf.Empty | unary | SWARM_SERVICE_DELETE | 113 | denied | client/finite.rs:delete_swarm_service | G7 |
| citadel.swarm.v1.SwarmService/GetServiceLogs | citadel.swarm.v1.SwarmLogsRequest | citadel.swarm.v1.SwarmLogsResponse | unary | SWARM_SERVICE_LOGS | 102 | denied | client/transport/mod.rs:open_resource_logs | G4 |
| citadel.swarm.v1.SwarmService/ListTasks | citadel.swarm.v1.ListSwarmTasksRequest | citadel.swarm.v1.ListSwarmTasksResponse | unary | SWARM_TASK_LIST | 94 | denied | client/finite.rs:list_swarm_tasks_filtered | G2 |
| citadel.swarm.v1.SwarmService/InspectTask | citadel.swarm.v1.InspectSwarmTaskRequest | citadel.swarm.v1.SwarmTaskMessage | unary | SWARM_TASK_INSPECT | 95 | denied | client/finite.rs:inspect_swarm_task | G1 |
| citadel.swarm.v1.SwarmService/GetTaskLogs | citadel.swarm.v1.SwarmLogsRequest | citadel.swarm.v1.SwarmLogsResponse | unary | SWARM_TASK_LOGS | 103 | denied | client/transport/mod.rs:task_logs | G4 |
| citadel.swarm.v1.SwarmService/ListNetworks | citadel.swarm.v1.ListSwarmNetworksRequest | citadel.swarm.v1.ListSwarmNetworksResponse | unary | SWARM_NETWORK_LIST | 96 | denied | client/finite.rs:list_networks_filtered | G2 |
| citadel.swarm.v1.SwarmService/InspectNetwork | citadel.swarm.v1.InspectSwarmNetworkRequest | citadel.swarm.v1.SwarmNetworkMessage | unary | SWARM_NETWORK_INSPECT | 97 | denied | client/finite.rs:inspect_network | G1 |
| citadel.swarm.v1.SwarmService/ListSecrets | citadel.swarm.v1.ListSwarmSecretsRequest | citadel.swarm.v1.ListSwarmSecretsResponse | unary | SWARM_SECRET_LIST | 98 | denied | client/finite.rs:list_swarm_secrets_filtered | G2 |
| citadel.swarm.v1.SwarmService/InspectSecret | citadel.swarm.v1.InspectSwarmSecretRequest | citadel.swarm.v1.SwarmSecretMessage | unary | SWARM_SECRET_INSPECT | 99 | denied | client/finite.rs:inspect_swarm_secret | G1 |
| citadel.swarm.v1.SwarmService/CreateSecret | citadel.swarm.v1.CreateSwarmSecretRequest | citadel.swarm.v1.SwarmResourceCreateResponse | unary | SWARM_SECRET_CREATE | 104 | denied | client/finite.rs:create_swarm_material | G7 |
| citadel.swarm.v1.SwarmService/UpdateSecretLabels | citadel.swarm.v1.UpdateSwarmResourceLabelsRequest | google.protobuf.Empty | unary | SWARM_SECRET_UPDATE | 105 | denied | client/finite.rs:update_swarm_material | G7 |
| citadel.swarm.v1.SwarmService/DeleteSecret | citadel.swarm.v1.DeleteSwarmSecretRequest | google.protobuf.Empty | unary | SWARM_SECRET_DELETE | 106 | denied | client/finite.rs:delete_swarm_secret | G7 |
| citadel.swarm.v1.SwarmService/ListConfigs | citadel.swarm.v1.ListSwarmConfigsRequest | citadel.swarm.v1.ListSwarmConfigsResponse | unary | SWARM_CONFIG_LIST | 100 | denied | client/finite.rs:list_swarm_configs_filtered | G2 |
| citadel.swarm.v1.SwarmService/InspectConfig | citadel.swarm.v1.InspectSwarmConfigRequest | citadel.swarm.v1.SwarmConfigMessage | unary | SWARM_CONFIG_INSPECT | 101 | denied | client/finite.rs:inspect_swarm_config | G1 |
| citadel.swarm.v1.SwarmService/GetConfigData | citadel.swarm.v1.InspectSwarmConfigRequest | citadel.swarm.v1.SwarmConfigDataResponse | unary | SWARM_CONFIG_DATA | 110 | denied | client/finite.rs:inspect_swarm_config | G7 |
| citadel.swarm.v1.SwarmService/CreateConfig | citadel.swarm.v1.CreateSwarmConfigRequest | citadel.swarm.v1.SwarmResourceCreateResponse | unary | SWARM_CONFIG_CREATE | 107 | denied | client/finite.rs:create_swarm_material | G7 |
| citadel.swarm.v1.SwarmService/UpdateConfigLabels | citadel.swarm.v1.UpdateSwarmResourceLabelsRequest | google.protobuf.Empty | unary | SWARM_CONFIG_UPDATE | 108 | denied | client/finite.rs:update_swarm_material | G7 |
| citadel.swarm.v1.SwarmService/DeleteConfig | citadel.swarm.v1.DeleteSwarmConfigRequest | google.protobuf.Empty | unary | SWARM_CONFIG_DELETE | 109 | denied | client/finite.rs:delete_swarm_config | G7 |
| citadel.swarm.v1.SwarmService/CreateSystemService | citadel.swarm.v1.CreateSystemSwarmServiceRequest | citadel.swarm.v1.SwarmServiceMutationResponse | unary | SWARM_SYSTEM_SERVICE_CREATE | 116 | denied | client/finite.rs:create_swarm_service | G7 |
| citadel.swarm.v1.SwarmService/UpdateSystemService | citadel.swarm.v1.UpdateSystemSwarmServiceRequest | citadel.swarm.v1.SwarmServiceMutationResponse | unary | SWARM_SYSTEM_SERVICE_UPDATE | 117 | denied | client/finite.rs:update_swarm_service | G7 |
| citadel.volumes.v1.VolumeService/List | citadel.volumes.v1.ListVolumesRequest | citadel.volumes.v1.ListVolumesResponse | unary | VOLUME_LIST | 50 | allowed | client/finite.rs:list_volume_models | G2 |
| citadel.volumes.v1.VolumeService/Inspect | citadel.volumes.v1.InspectVolumeRequest | citadel.shared_models.v1.VolumeResponse | unary | VOLUME_INSPECT | 51 | allowed | client/finite.rs:inspect_volume | G1 |
| citadel.volumes.v1.VolumeService/Create | citadel.volumes.v1.CreateVolumeRequest | citadel.shared_models.v1.VolumeResponse | unary | VOLUME_CREATE | 52 | restore-only | client/finite.rs:create_volume | G1 |
| citadel.volumes.v1.VolumeService/Remove | citadel.volumes.v1.RemoveVolumeRequest | citadel.volumes.v1.RemoveVolumeResponse | unary | VOLUME_DELETE | 53 | restore-only | client/finite.rs:delete_volume | G1 |
| citadel.containers.v1.ContainerService/Processes | citadel.containers.v1.InspectContainerRequest | citadel.containers.v1.ContainerProcessesResponse | unary | CONTAINER_PROCESSES | 118 | allowed | client/finite.rs:container_processes | G1 |
<!-- /operations -->

Container inventory observations include mount points and an explicit
`mountsObserved` flag. Core persists these observations with the container's
owner-node identity and freshness fence for backup coverage reads. An observed
empty mount list is distinct from missing inventory; coverage reads do not issue
additional Container inspection commands.

### Container health observations

Platform info carries the security update count from the complete PackageKit result, including packages beyond the 100 displayed. An absent count means unknown.

Container collection can request health metadata with the additive
`ListContainersRequest.observe_health` flag. Local, Direct and Edge collection
use bounded read-only inspection of the exact container on its owning daemon.
`ContainerMessage.healthObservation` contains typed summary evidence, never probe
commands or output. Older Agents omit it, which Core presents as Unknown.

Health/OOM notifications trigger a targeted observation; ordinary lifecycle
notifications keep their state-only fast path. Background container observations
run through the existing bounded resource lanes every minute; evidence expires
after three minutes. Core preserves the inspection timestamp, fences stream gaps, and
retains existing generation and Edge-session checks. Expired or future-dated
health evidence is Unknown; Agent and Core clocks should remain synchronized. Statistics and heartbeats
cannot renew health evidence. No new Agent command or Swarm-worker allowlist entry
is needed.

Explicit inspection adds effective health-check settings and at most five recent
probe results (4,096 characters per output). Core applies Inspect authorization
and redaction; list, realtime summary, and retained health history omit this
sensitive detail. `healthMetadataObserved` distinguishes absent metadata from a
confirmed absent check on older Agents.

Core owns retained history, aggregation, retention and HTTP/realtime authorization;
these are not Agent protocol fields. Lists and history omit probe commands/output;
explicit probe details require Inspect permission. See
[container monitoring](content/docs/resources/docker/containers.md) for user behavior
and [the persistence reader](../src/infrastructure/adapters/src/persistence/postgres/platforms/reader/container_health_history.sql)
for history ranges and grouping.

### Container process snapshots

`ContainerService/Processes` and `CONTAINER_PROCESSES` (118) perform a bounded,
read-only Docker process-list query on the resolved owning daemon. No caller-supplied
`ps` arguments are accepted: fixed columns include user, host PID, parent PID,
CPU time and executable name, excluding command arguments and environment.
Responses contain at most 1,024 rows of five cells (128 characters per cell).
The operation is permitted on Swarm nodes with the same routing as inspection.

Core authorizes Platform Read plus Inspect for both the initial
`GET /api/v1/containers/{id}/processes` and `container-processes:<container UUID>`.
The group sends `ContainerProcessesRefresh` on join/reconnect and
`ContainerProcessesUpdated` snapshots on scoped statistics and lifecycle events.
Each event shares a bounded runtime read across authorized viewers. No subscriber
means no process read; no process history or separate polling worker is created.
Failed live reads send an unavailable snapshot rather than closing the shared
connection. Revocation uses the existing authorization lease checks.

### Direct request audience and admission

Direct Agents require `CITADEL_AGENT_ID`, the nonzero Platform or dedicated Build
Pool UUID from Citadel's generated install command. Core binds requests to the ID
of the authorized resource, independently of its network address. Agent startup
parses and canonicalizes its configured UUID; request headers cannot select the
recipient's identity. Signed requests use the canonical lowercase hyphenated UUID.
[Bound sessions](#connection-bound-policy) use that UUID for Platforms and
`BuildAgentPool/<uuid>` for Build Pools.

For new Direct Platforms, the form generates a UUID once and keeps it in the form
draft, includes it in setup requests, and submits it as `agentId` on creation.
Registration uses it as the Platform ID and authenticates the initial handshake
with that ID. API clients can obtain an ID from the setup endpoint instead.
Existing Platforms and saved Build Pools use their persisted IDs. Key rotation
and address changes retain the resource ID. Distinct Agents must not share IDs.

The signed preimage is `citadel-direct-v3\0 || SHA256(audience) || timestamp_le ||
nonce || method_path || SHA256(opening_protobuf)`. The audience hash travels in
`x-audience-sha256-bin`. Missing or mismatched audiences are rejected. There is no
fallback to messages without an audience.

For signed requests the Agent verifies the audience, timestamp and signature
before polling a request body. For bound sessions it checks the authenticated
socket and scoped audience. At most eight opening requests share admission,
each bounded to 16 MiB plus
the framing header and ten seconds. Cancellation and timeout release admission.
For signed requests the Agent checks body integrity and consumes the nonce atomically before dispatch.
The update-admission permit remains held until the response body finishes or is
dropped. Its wrapper forwards complete HTTP body frames, including gRPC status
trailers, so normal replies and streamed failures retain their protocol status.

Core applies its configured host allowlist to HTTP/2 `:authority` as well as HTTP/1
`Host`. If an HTTP/2 request supplies both, they must agree. The Edge gRPC hostname
must be in that allowlist.

### Data-operation admission

`ReserveData` binds a unique operation, run/attempt, authenticated daemon,
Agent authority and admission generation before helper creation. Its data slot
and shared heavy-work permit survive gaps between helper commands and Edge
connection replacement. A structured busy/fenced refusal proves non-execution;
an ambiguous response requires reconciliation, never blind retry.

Backup helpers carry the operation and authority labels. Creation is recorded
before calling Docker; starts and binary execution retain a command guard.
`ReconcileData` fences late admissions, waits for active commands to end, verifies
helper ownership and confirms deletion before releasing the Agent permit. A
changed Agent authority cannot confirm an old operation. Swarm-node profiles
allow these admission calls while retaining their existing helper/path/command
restrictions.

Core persists matching host occupancy before admission. Terminal data holds are
rechecked in pages of 16, with five-second probes and 30 seconds between pages.
Same-authority cleanup releases host and storage locks without replaying the run
or changing its terminal outcome. Unreachable or restarted Agents retain holds.

### Script execution

Direct and ordinary Edge Agents execute Deno actions under the same sandbox as
Core. Swarm-node sessions cannot check, run, or reconcile scripts work.
Both executors package the generated JavaScript SDK matching their build. The existing
source payload imports `citadel:sdk`; the receiving executor maps that specifier to
its local read-only asset. No SDK download or additional wire field is required.

Remote actions require HTTPS for Core's public API and Agent transport; plaintext
Edge Agents advertise no scripts slots. Direct calls retain signed-body
verification and configured CA trust. Agents need a trusted public Core HTTPS
certificate; private CAs must be installed in the Agent's system trust store.

Core commits the run/attempt, physical daemon, authority and admission generation
before transmitting source or credentials. Deno has no subprocess or host
environment access, and network access is limited to the configured Core origin.
Its short-lived run-as token is checked against the current running attempt and
cancellation flag on every API authentication. It grants no permissions beyond
the run-as actor. Core additionally requires Execute on the selected Agent resource.

Admission shares the physical-host heavy budget with builds and backups. A busy
Agent returns an explicit not-started response. Lost responses and duplicate
attempts do not permit replay. Reconcile fences delayed starts, requests cancellation,
and confirms cleanup only after the owned process has exited. An Agent restart
changes authority, so retained work needs explicit administrator recovery after
checking the original host. A progress viewer disconnect does not cancel the Core
run; loss of the Core-to-Agent execution stream cancels the owned Agent process.

## Agent TLS and proxy boundaries

Core and Agent automatically prefer X25519MLKEM768 for TLS 1.3 and retain
classical fallback. This does not enable TLS on HTTP endpoints or change
Direct request signatures or Edge identity proofs.

Core verifies the HTTPS origin of each Direct Agent or Build Pool. Edge verifies
the configured Core HTTPS origin on enrollment and reconnect. A TLS-terminating
proxy presents its own certificate and controls protection of the second hop.
Both clients check the configured DNS name or IP and retain native trust when
a private CA bundle is supplied. HTTP remains available on isolated networks
when the selected transport policy permits it.

In `ReverseProxy` mode the Edge gRPC listener requires a trusted socket peer,
one valid `X-Forwarded-For` chain and one `X-Forwarded-Proto: https` header.
These checks run before Edge authentication. They do not authenticate an Agent
or encrypt the private upstream. See the [transport guide](content/docs/operations/tls-and-secure-agent-transport.md)
for deployment details.
