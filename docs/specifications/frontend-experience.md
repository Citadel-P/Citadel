# Frontend experience

A contributor adding a resource should be able to predict where a setting
belongs, how it is saved and how it stays current. Use the
[Registry feature](../../src/frontend/src/features/registries/) for a typical
resource and [Deployment](../../src/frontend/src/features/deployments/form/)
for a workload with runtime state.

## Choose a surface

| User task | Reference and behavior |
| --- | --- |
| Find and compare resources | [Resource list](../../src/frontend/src/pages/resource-list.tsx). Preserve scoped filters, distinguish loading from an empty result and expose sort controls only when the ordering works. Sort on the underlying quantity, including for live metrics. |
| Create or edit configuration | [Resource registration](../../src/frontend/src/features/index.tsx) and [FormBuilder](../../src/frontend/src/components/custom/form-builder.tsx). Use the shared permission gate, validation, actions and navigation. |
| Identify a saved resource | [Resource detail header](../../src/frontend/src/components/custom/resource-detail-header.tsx). Show stable identity, locked fields and useful runtime metadata. Keep actionable settings in Config. |
| Complete one focused task | [Dialog primitives](../../src/frontend/src/components/ui/dialog.tsx). Keep the action and its consequences visible. Explain when a nested operation, such as creating a credential, persists independently. |
| Review account or license state | [Profile](../../src/frontend/src/features/profile/index.tsx) and [License](../../src/frontend/src/features/license/index.tsx). Pair summaries with focused actions. Avoid a page-wide draft or preview for independently saved preferences. |

## Form layout

- Respect the user's layout width, density and appearance. On workload
  creation, start with Platform in its own section. When a saved association
  becomes immutable, use header metadata. For backups the source and
  repository lock only after a successful run.
- Keep one visual frame around the form, with sections separated inside.
  Place the control below its label and hint. Short hints can share the title
  line. Keep related split rows responsive and put dependent settings and
  warnings below the choice that reveals them. Align the Edited indicator
  to the right of the field heading.
- Use segmented controls for two or three short, fixed choices when they fit.
  Keep searchable selectors for resources and longer lists. Use steppers for
  counts and retain canonical units when changing displayed units.
- Use the [right-hand navigation](../../src/frontend/src/components/custom/form-navigation.tsx)
  for long forms. Indent child sections, expose the active location, respect
  reduced motion and keep actions near the outline. Check the final section
  with sticky page tabs and a short viewport. On smaller screens the form
  provides inline navigation and a bottom action bar.

## Host Compose directories

Platform Config and the Host files choice in Add Stack share the authorized
directory read. Show the parent directory field directly when an administrator
can add the first directory. Submit the path only on **Add directory** and
refresh the authorized list after a successful change. Never include the
path in a Stack draft, URL, mutation cache or activity. Only an administrator
with management access on a qualifying connection can see and remove
[approved directories](../decisions/0019-host-directory-approval.md).
Installed entries show IDs and capabilities only. A failed refresh must
discard cached choices, paths and the active review.
On direct HTTP, an authorized
metadata-only response shows the IDs and setup help and explains how to
connect locally or over HTTPS before linking. Hide the project picker and
keep the other sources available. A rejected request and a permission
denial must discard cached IDs. Swarm cannot select Host files. See the
[Host directory access decision](../decisions/0018-host-compose-access.md).

## Platform security

Lead with policy findings and host security updates. Keep the two checks and
their actions separate. On narrow screens show both checks above the policy
editor. Platform Write controls manual checks. Readers without policy management
access can inspect the saved configuration, including each rule and ceiling.

Use the reported security count independently of the bounded package list.
Open lists containing security packages and initially filter mixed lists to
security packages. Keep routine lists collapsed until requested. A stale report
retains its last known details. A missing security count cannot imply a clean
check. See the [host update tests](../../src/frontend/src/features/platforms/forms/host-updates.test.tsx)
and [policy tests](../../src/frontend/src/features/platforms/forms/platform-security.test.tsx).

## Saving and updating

A [draft](../../src/frontend/src/lib/form-drafts.ts) is scoped by server,
token issuer, actor and form key. FormBuilder discards a draft when the
schema version or sanitized saved values change. The sanitizer recognizes
common sensitive field names. Set `persistDraft: false` on opaque sensitive
fields. Scripts and Compose text can persist verbatim, so use Bindings for
secrets. Keep a draft after a failed save. On success, clear it only if the
stored draft still matches the submitted one.

Apply the [shared realtime rules](realtime.md) to lists, tabs and headers.
A stale or partial observation must not present an obsolete count as current.
Reuse resource icons and provider marks, typography tokens and semantic
status tones. Check light and dark themes on the development design-system
page described in [Development](../DEVELOPMENT.md#frontend-contributor-path).

Regression references include [forms](../../src/frontend/src/components/custom/form-builder.test.tsx),
[drafts](../../src/frontend/src/lib/form-drafts.test.ts), [summary updates](../../src/frontend/src/pages/workload-summary.test.tsx)
and [frontend boundaries](../../src/frontend/src/test/architecture.test.ts).
