# 0023 · Open a Host environment file when its tab is selected

**Status** · Accepted. Supersedes the environment tab interaction in [0022](0022-host-input-preview.md).

## Context

Web Editor opens an authorized file when the user selects its tab. Host
environment files required a second click even after the user chose a file.

## Decision

In Add Stack and the linked editor, selecting an environment tab requests
that file just like selecting a config tab. Keep **Hide** for environment
files and the initial **Reveal** step for label files.

## Consequences

Selecting an environment tab can display credentials immediately. Loading
the project alone keeps those values out of the browser. Existing access
checks apply to every read. Hiding the file or leaving its tab clears the text.

## Evidence

See the [shared Host file preview](../../src/frontend/src/features/stacks/form/host-file-preview.tsx)
and [Stack form tests](../../src/frontend/src/features/stacks/form/host-source.test.tsx).
