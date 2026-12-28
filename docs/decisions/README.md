# Architecture and product decisions

Each record explains a choice that affects several features or would be costly
to reverse. The [specifications](../specifications/README.md) describe what the
current system guarantees. [Architecture](../ARCHITECTURE.md) defines ownership.

The initial records are retrospective. **Accepted** means the choice is in
effect in this repository. Evidence links identify the implementation, tests
or published policy. Trade-offs are a present-day assessment. They do not
imply that every alternative was prototyped or that a historical vote occurred.

| Record | Decision |
| --- | --- |
| [0001](0001-realtime.md) | Reconcile HTTP reads and realtime events in shared code |
| [0002](0002-execution-boundary.md) | Keep orchestration in Core and execution at the target |
| [0003](0003-hybrid-cryptography.md) | Separate hybrid signatures from negotiated TLS |
| [0004](0004-direct-sessions.md) | Bind optional Direct sessions to one physical connection |
| [0005](0005-durable-operations.md) | Give accepted operations a lifetime independent of the client |
| [0006](0006-secret-resolution.md) | Resolve external secret values during execution |
| [0007](0007-generated-contracts.md) | Generate reviewed HTTP models and keep policy in adapters |
| [0008](0008-workload-health.md) | Report runtime health separately from operation results |
| [0009](0009-postgresql.md) | Support PostgreSQL 19 for the control plane |
| [0010](0010-release-compatibility.md) | Target one current Core, Agent and frontend build |
| [0011](0011-community-capabilities.md) | Preserve established Community capabilities, including backup schedules |
| [0012](0012-backup-consistency.md) | Define workload backups by storage and consistency boundary |
| [0013](0013-viewer-alerts.md) | Show Viewers alert events for readable resources |
| [0014](0014-operator-alerts.md) | Give Operators the same owner-based event visibility as Viewers |
| [0015](0015-host-compose-sources.md) | Keep Compose projects in their existing host directories |
| [0016](0016-host-compose-ownership.md) | Separate Host project links, container ownership and deployment approval |
| [0017](0017-host-compose-releases.md) | Confirm Host releases against reviewed inputs and observed effects |
| [0018](0018-host-compose-access.md) | Separate Host directory discovery from project access |
| [0019](0019-host-directory-approval.md) | Approve read-only Host directories from Citadel (superseded by 0020) |
| [0020](0020-host-project-paths.md) | Load a single Host project without sharing its parent |
| [0021](0021-host-compose-preview.md) | Preview selected Host Compose YAML before linking |
| [0022](0022-host-input-preview.md) | Open individual Host project inputs in the Stack editor |
| [0023](0023-host-environment-tabs.md) | Open a Host environment file when its tab is selected |

## Recording a decision

Use the next number and a short filename. Start from the [template](template.md).
Describe the constraint, chosen behavior, trade-off and evidence. If the
historical rationale is unknown, say so. Keep proposals in the issue or review
until adopted. Update this index and the affected specification together.

When a decision changes, add a new record, mark the previous one
**Superseded by** with a link, and link back from the new record.
Preserve the earlier reasoning. A routine bug fix, experiment or visual
preference usually belongs in tests, a design note or a change review.
