# 0016 · Delegate Host file access per Platform

**Status** · Accepted

## Context

A new Stack has no resource ID for an override. Selecting a project can
expose private inputs before the Stack exists.

## Decision

Supersede the administrator-only selection and write rule in
[0015](0015-host-stack-source.md). Use the existing Platform permission
`ManageHostStackFiles` together with Stack Write and private file access.
The executor limits delegated selection to configured roots. All creation
and edits require a writable mapping. Keep administrator direct-path access
for existing projects and keep Apply and container review independent.

## Consequences

Grant access only to trusted maintainers. Use dedicated project roots.
A Stack override can grant editing on a linked Stack without granting
creation across the Platform. Revoking directory access leaves approved
deployment inputs and existing ownership rules in place.
