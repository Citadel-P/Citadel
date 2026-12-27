# Engineering specifications

Use these references when changing behavior that crosses subsystem boundaries.
They describe the current implementation, including what happens when a
request is interrupted, access changes or a dependency disappears.

## Control plane and recovery

| Start with a question | Read |
| --- | --- |
| Can a replacement connection take over an in-flight command? | [Direct and Edge Agents](agents.md) |
| What if a live event arrives while the page is loading? | [Realtime synchronization](realtime.md) |
| Docker succeeded but Core could not save the result. What can be retried? | [Durable operations and recovery](durable-operations.md) |
| What did the run protect, and what can a restore overwrite? | [Backups and restoration](backups.md) |
| Which value wins, and what happens if a provider rotates or removes it? | [Credentials and secret bindings](secret-bindings.md) |
| What can a caller still do after revocation or license expiry? | [Authorization and licensing](authorization-and-licensing.md) |
| What evidence allows maintenance to end after an interrupted update? | [Application updates and recovery](application-updates.md) |

## Workloads and infrastructure

| Start with a question | Read |
| --- | --- |
| How can a healthy workload have a failed deployment? | [Workload lifecycle](workload-lifecycle.md) |
| What does linking a Host Compose project authorize? | [Host source boundary](workload-lifecycle.md#host-source-boundary) |
| Can a late Docker event undo a newer change? | [Runtime observations](runtime-observations.md) |
| Why can a chart and an alert disagree? | [Monitoring and alerting](monitoring-and-alerting.md) |
| Which Git revision will a trigger or rollback deploy? | [GitOps and automation](gitops-and-automation.md) |
| Did a successful build change the running image? | [Builds and Build Pools](builds-and-build-pools.md) |

## Interfaces and distribution

| Start with a question | Read |
| --- | --- |
| Which page patterns, controls and draft rules apply? | [Frontend experience](frontend-experience.md) |
| Which schema owns a field, and what must be regenerated? | [API and integration contracts](api-contracts.md) |
| Which artifacts, engine and storage does an installation use? | [Installation and distribution](installation-and-distribution.md) |

## Using and maintaining these references

[Architecture](../ARCHITECTURE.md) defines ownership and dependency rules.
[Decision records](../decisions/README.md) explain the choices behind the
current behavior and the trade-offs involved.
The [Agent protocol](../agent-protocol.md) owns wire details. The
[cryptographic inventory](../security/cryptographic-inventory/README.md)
tracks trust boundaries and key custody. Keep setup and recovery instructions
in the [product documentation](../content/docs/).

Follow the implementation and regression links before changing a guarantee.
If the code, tests and specification disagree, identify the intended behavior
before changing any of them. Update the affected specification and regression
coverage in the same change. Keep proposals and investigation notes in the
issue or review so a planned feature cannot be mistaken for shipped behavior.

Use [Development](../DEVELOPMENT.md) for commands and the
[test guide](../../test/README.md) for fixture isolation. Run restore, upgrade
and other destructive scenarios only against disposable resources.
