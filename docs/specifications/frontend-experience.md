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

## Git Stack form

Pair the repository with its branch and the two path editors with each other
when the form has room. Keep path discovery beside each label. Append a
selected path once to the matching editor as a single undoable edit.
Preserve existing lines and override order. Use **Browse** for the selected revision. Show **Deployed** under **Files** after deployment
and offer a comparison only for distinct revisions of the same repository.

## Git Stack releases

Show the recorded branch and working directory in **Source**. Give Git
releases a separate **Commit** column with a short SHA and full SHA copy
action. Never substitute the current branch tip for a missing revision.
Keep Compose, environment and watch paths grouped by purpose in **Preview Config**.

## Host Stack editor

Show load failures and file conflicts as inline errors. An empty discovery
result is informational. If the path lacks a Compose filename, prompt for
a `.yaml` or `.yml` file before contacting the host.

On Add Stack, a preview with existing unmanaged containers changes the
primary action from **Create Stack** to **Import Stack**. Explain the change
beside the preview. Carry the file selection and settings into import review
without creating a Stack. Changing the selection requires a new preview.

Keep the Stack form and shared file tabs. Separate **Save Changes** for
settings, **Save to host** for selected file drafts and **Deploy** for persisted
inputs. Load text on demand. Keep it out of persisted form drafts and shared
query caches. Refresh clean tabs and preserve dirty ones on external edits.
Keep unsaved text through routine token renewal, scoped to the same login,
actor, Stack and permissions. Clear private state on access loss or a new
login. A pending or failed comparison must never reveal the underlying
editor. A lost Apply permission cancels the deployment review.

Require administrator access for path selection and file saves. Linked file
text also requires Stack Write, binding access and private file visibility.
Respect the executor's per-file write flag and Stack binding write permission.
Highlight resolved Citadel bindings in Host Compose files using the Web Editor
rules. In expressions such as `${APP_MODE:-development}`, highlight only the
bound name. Refresh highlights when bindings change without rereading files.
Show **Deploy** or **Redeploy** once in both expanded and collapsed Stack
headers for every source, subject to the same permissions in both layouts.
Return **Redeploy** to its outline style when the Stack has no pending
changes or available updates. An image update alone highlights the button
without a pending configuration animation.
Use the standard Stack confirmation for unchanged files. Show a red error
banner for invalid or unavailable Host files. Keep pending file changes and
administrator review requests as warnings, and list inputs that need review.
Apply realtime observations even at the same Stack row version. Explain the
comparison in **Pending host changes** and use the shared pending action
animation when deployment is available. Clear the notice on restoration.
Put **View changes** in this banner on every tab. Suppress the generic file
notice for Host Stacks. Mark changed file tabs separately from unsaved edits.
Show the selected file's unmasked Monaco diff only to authorized file readers.
Compare against the initial or last deployed version. Discard old text on
selection, access and source changes, including when a refresh fails.
Pass the revision from the current confirmation to the shared Apply task.
See [Host files](../content/docs/resources/stacks/host-files.md) and the
[editor regressions](../../src/frontend/src/features/stacks/form/host-editor.test.tsx).
