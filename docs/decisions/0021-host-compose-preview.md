# 0021 · Preview selected Host Compose YAML before linking

**Status** · Accepted. Dependency visibility superseded by [0022](0022-host-input-preview.md). Updates the preview in [0020](0020-host-project-paths.md).

## Context

The file list alone cannot show whether the user selected the intended
services, images and overrides. Compose YAML can contain inline credentials.
There is no Stack on which to check document permissions before linking.

## Decision

Allow a human administrator with Host management rights to explicitly
request the original selected YAML from the existing load or link review.
Reuse the validated inputs and the private response path. Keep directory
discovery and default API responses free of document contents. Never
include rendered values, environment or label contents, or mounted data.

## Consequences

The preview can show inline values. It stays in memory and grants no
write access. The existing [link checks](../specifications/workload-lifecycle.md#host-source-boundary)
and linked document permissions still apply. The UI shares tabs, editor
controls and variable references with managed files while keeping Host
content outside their draft and save lifecycle.
