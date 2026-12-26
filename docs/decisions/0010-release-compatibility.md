# 0010 · Target one current Core, Agent and frontend build

**Status** · Accepted

## Context

A new Agent operation can change required identity, message fields or cleanup
evidence. Permanent compatibility branches across every pre-release combination
would make the guarantees of a successful call depend on the peer version.

## Decision

Develop against one current set of Core, Agent and frontend contracts. Update
producers, consumers, generated artifacts and tests together. Preserve explicit
checks for protocol support and installed state. Use the repository version
resolver for release identity.

## Consequences

An operator can encounter older Agents during a coordinated upgrade.
A missing update capability may require manual replacement. A matching version
string alone cannot prove support. This policy does not permit discarding
volumes, replacing credentials or rewriting migration history. A transition
with retained data needs its own eligibility and recovery checks.

## Evidence

[Development contract](../DEVELOPMENT.md#agent-development) ·
[Agent replacement](../agent-protocol.md#central-agent-replacement) ·
[Installation and distribution](../specifications/installation-and-distribution.md)
