# 0016 · Separate Host project links, container ownership and deployment approval

**Status** · Accepted

## Context

A CLI update can replace a container while preserving its Compose project,
service and replica labels. Those labels help users find the Stack, but
they cannot identify who created the replacement. Automatically inheriting
access could expose its logs or allow control of an unrelated container.

## Decision

Reserve the project name on the selected daemon. **Add Stack** links files
for an empty project. **Import Stack** reviews existing container IDs.
Keep navigation to the linked Stack independent of container access.

Default to Strict membership. Keep newly admitted IDs suspended until a
fresh, complete inventory verifies the reviewed containers and their
settings. An administrator can separately approve Automatic membership
within reviewed service, replica, network and storage limits. Keep project
deployment disabled by default and independently revocable. A confirmed
deployment alone grants no container access.

## Consequences

Users can keep deploying through the CLI or enable Citadel deployments
while retaining manual review of replacements. Even a healthy service can
await review. If monitoring loses continuity and no verified member
survives, Automatic requires fresh review. **Stop managing** removes the
link and releases its reservations while preserving host files and workloads.

## Evidence

[Import and container access](../content/docs/resources/stacks/host.md#import-and-container-access) ·
[Ownership rules](../../src/features/stacks/src/host/ownership.rs) ·
[Membership checks](../../src/infrastructure/adapters/src/persistence/postgres/stacks/host/members.rs) ·
[CLI replacement tests](../../test/scripts/host-stack-cli.sh)
