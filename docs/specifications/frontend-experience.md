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

## Workflow designer

[Workflows](../../src/frontend/src/features/workflows/index.tsx) uses the
standard resource table, selection, tag filter, row menu and bulk delete.
The [resource form](../../src/frontend/src/features/workflows/form/index.tsx)
registers Add and Edit for the current actor. FormBuilder owns validation
and browser drafts for metadata, parallelism, the optional
[automatic trigger](gitops-and-automation.md#workflow-triggers), the designer
and alerts. Drafts distinguish blank, copy and edit forms and
are scoped by actor and source revision. Raw YAML uses the same browser
draft and credential exclusions as the other fields. Copies start with
automation paused.

Config contains the designer. The shared header saves metadata and tags
against the displayed revision once Config is clean. Edit and Duplicate load
one authorized definition. The header sends only changed metadata and the
version. Successful header edits clear the old revision from the URL and
preserve the active tab. The server applies all selected tags before
returning workflow summaries. Stack and Deployment membership lookups
request summaries scoped to the workload. Runs lists the selected
workflow's executions across revisions. History scopes activities to that
workflow, including each final outcome and a link to the run. The list
shows the workflow name, trigger, step count, latest run and tags from
the summary. Resource names stay in the designer and run details. The
list does not load the Stack catalog. Opening a run link requests
that run by ID. One-time Stack runs open independently of the form.
Both run forms use [shared settings](../../src/frontend/src/features/workflows/settings.tsx)
for target review and readiness. Retrying an unchanged start after an
ambiguous response keeps its request ID. Changing one target preserves
the reviewed version of the other.

The [node registry](../../src/frontend/src/features/workflows/nodes.ts)
defines the actions, defaults, labels and input types used by the canvas,
inspector and YAML editor. YAML and FormBuilder share validation for names,
descriptions and parallelism. Switching to YAML keeps the current target
subscriptions. Edits and imports request additional catalogs only when
the document references them.

The [designer](../../src/frontend/src/features/workflows/designer.ts)
keeps stable step identities through dragging and reconnecting. Steps can
fork or wait for several dependencies. Start has no input. Reject cycles.
Disconnected branches are editable locally. Connect or remove them before
switching to YAML or saving. The grouped step picker, connection controls
and inspector support editing without dragging. The optional desktop
library also supports drops. Automatic layout centres parallel branches
by depth. Structural edits keep automatically arranged graphs aligned.
Expanding the editor retains the designer's undo history and the same
FormBuilder draft, validation and save action. Backup target IDs travel with their step
through undo and redo. Row versions remain tied to the reviewed IDs.
Editing unrelated YAML fields keeps those versions. Refresh settings
preserves alert selections and keeps the same request ID for a retry
when the reviewed targets and their versions are unchanged.
Step errors mark the affected cards. Review selects the first invalid step.
Repeating a Script requires sequential steps. Each Deployment needs a
different target.

The [YAML editor](../../src/frontend/src/features/workflows/yaml.tsx) registers
a [local JSON Schema](../../src/frontend/src/features/workflows/yaml-schema.ts)
for `file:///workflow.yaml` in the shared Monaco YAML service. It derives
action fields and help from the node registry. Only the active editor model
receives completions from authorized catalogs and earlier steps. The workflow
parser validates graph rules and resolves references before Apply.
FormBuilder restores unfinished text in YAML mode. Preview compares that
text with the saved definition, and Reset clears the entire form draft.
Monaco displays diagnostics inline. Review errors focuses the editor.
Invalid text blocks switching to Visual. Apply YAML and Visual both transfer
valid text into the visual draft. Unapplied edits block Save, Run and other
tabs. Import and Apply never save or start a run. Saving commits the graph and
configuration together against the reviewed revision. A stale revision
requires reopening the latest version. Disabled Save and Run actions expose
their reason on hover and keyboard focus.

Manual starts, historical links and restored runs share one
[top sheet](../../src/frontend/src/features/workflows/run-sheet.tsx).
In-app links use the operations tracker so the current form stays mounted.
Shared URLs open the same sheet over the workflow list. The
[workflow observer](../../src/frontend/src/layout/operations/workflow-observer.tsx)
restores minimized runs by ID through the authorized run query. The tracker
shares its workflow subscription with the visible page. Closing, minimizing
or maximizing leaves execution running. Losing access clears the viewer.
If a start request finishes after the user has opened another run, the
selected run stays open.

Workflow runs use the shared [operation header](../../src/frontend/src/components/custom/operation-header.tsx)
with a compact progress summary beneath the name. Failed or unconfirmed steps
link to their details in place. The run menu exposes technical details and
alert status. Workflow, backup and release links open in a new tab to preserve
the selected step and the underlying page.

The [Runs table](../../src/frontend/src/features/workflows/form/runs.tsx)
uses each run's saved steps across workflow edits. It shows the matching
step or a count for parallel steps, with separate success and skip counts.
Only active runs tick. A terminal run without a finish time has no duration.

Execution uses the [step viewer](../../src/frontend/src/features/workflows/steps.tsx)
and follows the active step until a selection pins its output. Graph selection
and one-based `step` links reveal a step. A `line` link addresses a rendered
line in complete saved output before wrapping. Paginated receipts load earlier
entries before resolving a line. The read-only [YAML tab](../../src/frontend/src/features/workflows/run-yaml.tsx)
serializes the run's stored definition without consulting current catalogs or drafts.
The operations tray hides the displayed run while tracking continues.
Log downloads read authorized child output on demand.
Run again confirms the current saved definition and rechecks the reviewed
targets before starting a new run.
See [graph tests](../../src/frontend/src/features/workflows/designer.test.ts),
[YAML round trips](../../src/frontend/src/features/workflows/yaml-definition.test.ts)
and [workflow interactions](../../src/frontend/src/features/workflows/workflows.test.tsx).

## History

The Activities resource keeps its URL and appears under Monitoring as History.
The default view shows activity events. `?view=operations` selects attempts
and `operation` resolves a copied ID through an authorized list read. The
resource History tab defaults to operations, remembers the selected view and
honors previous activity anchors. Resource filters remain fixed in both views.
History groups the two tabs in a segmented switch, separate from the
active view’s filters on the same row. Global Operations filters by resource
type, resource and platform where applicable. Resource-specific Operations
shows no filter controls. Both views use the
shared resource icons. Narrow toolbars show a Filters button with the active
count only when the view has filter choices.

Global Operations uses the Activities target link and icon. A resource's
own history omits that repeated target. Pulls link to the platform and
copies to the source workload, keeping the image or destination name
with the operation. Both views show the recorded initiator in User.
An absent initiator displays a dash.

Only the active view subscribes. An opened history entry reuses the operations
provider, shares an existing observer for the same attempt, and closes back
to the list. An entry opened from History alone stays out of session storage
unless the user explicitly minimizes it. Hiding that card removes its reference.

[History tests](../../src/frontend/src/features/activities/history.test.tsx)
cover isolated resource filters, links, reconnect hints and reopening output.

## Operation progress

The Operations and Alerts popups share the header, count badges, scrollable
previews, empty state and footer layout. Operations keeps a separate button
for each row action so users can pin or acknowledge a run without opening its
details. Each operation preview shows the action and elapsed time above
the current step or status and the resource name. The list uses existing
session state and realtime updates. Opening the list does not fetch logs.
Selecting a row closes the popup. Dismissing the sheet with Close or Escape
leaves the popup closed until the user opens it again.
Raw diagnostics stay in the detail view.

Opening an individual operation from the header or either History list opens the shared
[operation details](../../src/frontend/src/layout/operations/details.tsx)
sheet from the top, even while the run is active. Switching between logs
and activity keeps that position. Workflow runs always open from the top.
Other launch progress opens from the bottom.
Streamed tasks share the inspector's resource icon, name, status and
action. Keep elapsed time and the available platform visible. For image
pulls, Deployments and Stack changes, retain the compact stages on confirmed
completion and show the result in the visible log or beside collapsed logs.
Avoid a duplicate success banner. Preserve the error, expandable warnings
and separate policy findings. Only mark a stage failed on a reported failure.
Swarm acceptance must remain distinct from rollout completion.

Group operation log controls above the output. Offer timestamps only when
available. Pause live following while searching or reading earlier output.
Escape in search returns focus to the search button and keeps the sheet open.

In the inspector, show the resource name, action, status, initiating actor,
available timing and output. Resolve missing actor and target metadata
through the authorized History lookup for that attempt. Never infer the
initiator from the signed-in user. Keep launch progress steps and success
banners out of the inspector. Preserve failure diagnostics, policy findings,
activity links and permitted cancellation and recovery actions.
The operation header groups **Copy operation link** with **View activity**
when the run has a linked event. The copied URL resolves the operation ID
through History under the reader's permissions.

Inspecting a live stream keeps its existing owner. Restoring a minimized
sheet returns to the view that was minimized while that owner is available.
Build output uses the same realtime log subscription as the Builds page.
Copies show restore snapshots. Swarm actions link to the recorded event
without inferring rollout completion or duration.

Minimized runs and up to two desktop pins share a scrollable stack. Each
attempt has at most one card. Restoring or hiding one leaves the others in
place. Bottom notifications clear the visible height of the stack, including
when the selection toolbar moves it up. The [Operations tests](../../src/frontend/src/layout/operations/operations.test.tsx)
cover independent cards and recovery after a reload.

Use the shared [task sheet](../../src/frontend/src/components/custom/task-sheet.tsx)
for streamed operations. Identify the action and resource, show the platform
when known and retain the elapsed time after completion. Reflect reported
stages and use percentages only for measured work. A Swarm request can be
accepted while the rollout continues. Keep that distinction in the result.
Show warnings separately and expand available diagnostics on failure.
Cover these states in the task sheet tests and check the completed Stack
sheet on desktop and mobile in the visual suite.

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

## Roles

List system roles first, then custom roles. Sort each group alphabetically
and preserve the selected role by ID.
Share the permission table between role creation and editing. Count granted
resource types separately from their capabilities. Search **All** for available
permissions and **Granted** for assigned permissions. Filtering preserves hidden
grants. Existing roles save immediately and restore saved selections on failure.
Show the Admin system role's implicit Dashboard **Write** access in the table,
resource count and **Granted** filter. Explain that private dashboards remain
owner-only. Keep system roles read-only and preserve the ability to reduce access when
expansion is unavailable. Cover both flows in the [Roles tests](../../src/frontend/src/features/access/roles/index.test.tsx).

## Resource overrides

Filter resources by type and name without losing draft grants. The selection
count includes hidden rows across types. Changing a level retains compatible
capabilities. **None** removes the direct grant and leaves inherited access
unchanged. **Apply to form** updates the draft. Saving the parent form
persists the changes.

## Platform security

Lead with policy findings and host security updates. Keep the two checks and
their actions separate. On narrow screens show both checks above the policy
editor. Use the Platform security response's `canManage` flag for both manual
checks. Without it, show disabled buttons with a permission tooltip. Readers
can inspect the saved configuration, including each rule and ceiling.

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

On Add and Edit, group Platform availability and Maintenance windows under
Advanced. The Config banner links administrators to the relevant controls
without changing the pause. Use the same draft and preview flow on both forms.
Keep the enabled state, reason, recurring windows and absolute resume deadline
together. Remember the selected duration in the browser draft only. Restoring
it must never extend the pause. An expired deadline must be corrected before saving.

Apply the [shared realtime rules](realtime.md) to lists, tabs and headers.
A stale or partial observation must not present an obsolete count as current.
Reuse resource icons and provider marks, typography tokens and semantic
status tones. Check light and dark themes on the development design-system
page described in [Development](../DEVELOPMENT.md#frontend-contributor-path).

Regression references include [forms](../../src/frontend/src/components/custom/form-builder.test.tsx),
[drafts](../../src/frontend/src/lib/form-drafts.test.ts), [summary updates](../../src/frontend/src/pages/workload-summary.test.tsx)
and [frontend boundaries](../../src/frontend/src/test/architecture.test.ts).

## Image update cards

Use the same image comparison card in the Deployment and Stack tables.
Keep the Stack service name with its image and show changed services first.
Label unchanged services **Up to date** beside their short digest. Use
**Not checked** when a service has no recorded check time.
Show up to four services in one popover and link to the Stack for additional
updates. Each comparison expands its own digests. Copy always uses the full
value. Keep Git revision details and warnings alongside image comparisons.
The [Stack table tests](../../src/frontend/src/features/stacks/table.test.tsx)
cover the shared card and multi-service behavior.

## Git Stack form

Pair the repository with its branch and the two path editors with each other
when the form has room. Keep path discovery beside each label. Append a
selected path once to the matching editor as a single undoable edit.
Preserve existing lines and override order. Use **Browse** for the selected revision. Show **Deployed** under **Files** after deployment
and offer a comparison only for distinct revisions of the same repository.

Under **Files**, distinguish private attachments from Git source links.
For editors with reveal permission, open the attached `.env` or the first
attachment without reordering files. Load only the selected revision through
the audited file read. Read-only users select files explicitly. Preserve
replacement without reveal and keep locked tabs disabled.

## Git Stack releases

Show the recorded branch and working directory in **Source**. Give Git
releases a separate **Commit** column with a short SHA and full SHA copy
action. Never substitute the current branch tip for a missing revision.
Keep Compose, environment and watch paths grouped by purpose in **Preview Config**.

## Host Stack editor

Show the project name and service and container counts in the Host preview.
Expose the details on hover and keyboard focus. Show the filename once in
the file tabs. Keep download, expand and the read-only indicator beside
the tabs. Explain read-only access on hover and focus. Keep errors inline.

Mark encrypted environment file tabs with **SOPS** and show any setup
guidance below the editor. Collapse variable references by default unless
values are missing or links need review. Show a shared deferred check once
in the summary. Attribute keys to SOPS only from verified references.

Show load failures and file conflicts as inline errors. An empty discovery
result is informational. Allow a directory check to be retried after a
failure or a configuration change without reloading the form. Retrying
must not read any project files. Load a directory or an explicit Compose path.
Use the shared Stack file editor for a new writable directory. Show an
expanded info banner above the editor explaining when files are written.

For linked Host projects, reuse the Web Editor **Add file** menu, path
dialog and upload validation when the executor allows additions. Offer
creation and upload directly on a missing optional environment file tab.
Keep new files in the same draft, preview, reset and save flow
as edits. Preserve the selected destination on a targeted upload. For bulk
uploads, use known file roles and pending Compose references before guessing
from filenames. A metadata-only tab must retain the draft's original revision
for the save. Show conflicts inline and retain unconfirmed edits for review.

On Add Stack, a preview with existing unmanaged containers changes the
primary action from **Create Stack** to **Import Stack**. Explain the change
beside the preview. Carry the file selection and settings into import review
without creating a Stack. Changing the selection requires a new preview.

In **Preview Changes**, Web Editor and Git share the Host draft tabs.
Compare Web Editor Compose and attached files separately from masked Stack
settings. Keep file order, names and interpolation changes in settings.
Read only the selected saved revision through the authorized file endpoint,
outside the query cache. Never expose a private comparison without reveal
permission. A stale or denied file read must leave the settings tab usable.
Git repository files remain in the Git comparison.

Use the Stack FormBuilder actions for Host file drafts and settings.
**Preview** compares edited files against disk alongside the masked settings
diff. **Reset** immediately discards both. **Discard new file** and
**Change directory** confirm before discarding files and keep Stack settings.
Use the shared encrypted tab draft for new and linked Host files. Store only
a reference alongside sanitized form settings in local storage. Restore
through FormBuilder with the usual banner and no separate navigation dialog.
Bind the draft to its project and retain each original file revision. Block
saving incomplete or stale drafts. Retire confirmed edits after a partial save.
**Save Changes** sends edited files and changed settings together. Show
file comparisons and the configuration diff in one **Stack Updated** activity
for Host, Web Editor and Git. Retain unsaved drafts on failure. Retry only
settings if all Host writes succeeded. Omit reverted settings. After a save, discard the
previous file text before reloading. A failed refresh must never reopen that
old revision for editing. Hide drafts for temporarily unlisted inputs and
block saving until the inputs return or the user resets. A denied comparison
clears the private editor just like a denied download. Keep **Deploy**
separate. Load text on demand. Keep it out of plaintext storage and shared
query caches. Refresh clean tabs and preserve dirty ones on external edits.
Keep unsaved text through routine token renewal, scoped to the same login,
actor, Stack and permissions. Clear private state on access loss or a new
login. A pending or failed comparison must never reveal the underlying
editor. A lost Apply permission cancels the deployment review.

Activity details reuse the read-only Monaco editors and file tabs for
workload settings, scripts, builds, access, platform protections, backup
policies and dashboards. Render only recorded sections. Updates compare
changed sections. Completed applies start on **Snapshot** and offer
**Changes** when a baseline exists. Open a current file in the Stack
snapshot when one exists. Keep both views free of **Changed** badges
for Stack, Deployment and Swarm Service applies and Stack rollbacks.
In **Changes**, show only modified files and settings as Monaco diffs.
Place the inline and side-by-side controls beside the view selector
only while a diff is visible. Let the toolbar wrap on narrow screens.
If the selected tab has no changes, open the first visible difference.
Show a message when no changes were recorded.
Rollbacks start on the comparison.
Keep failed attempts distinct from deployed state. Do not fetch current
resource data to fill missing history. Load protected Stack files through
the same permission-checked single-file reader as **Stack Updated**.

For Workflow creation, update and deletion, record the
[configuration snapshot](../../src/infrastructure/adapters/src/persistence/postgres/workflows/activity.rs)
in the versioned write transaction. Update captures both revisions and their
tag links. One set of resource labels per event keeps comparisons independent
of live catalogs. The workflow tombstone retains no configuration. Activity
lists omit snapshots. Detail reads require the owner and access to targets
from both revisions. Explain when the snapshot is unavailable. Keep revision
numbers out of workflow activity sheets.

The [workflow activity viewer](../../src/frontend/src/features/workflows/activity.tsx)
reuses the workflow YAML serializer for execution settings and groups name,
description and tags under Configuration. Keep both tabs visible, open the
first changed section and show unchanged sections as read-only snapshots.
Omit coordinates and report layout-only edits separately.

Run activities read the exact authorized run by ID. Show failed and unconfirmed
steps in one expanded alert and omit any repeated run-level reason. Keep the
link to the run even when its details are unavailable. For successful and
cancelled runs, summarize the trigger, completed steps and elapsed time.

For **Stack Updated**, open the first visible file change in the Monaco
comparison used by Releases. Load one file at a time. Count visible file
changes once beside the tabs and omit per-tab **Changed** badges.
Show **Configuration** when the same save changed Stack settings and
exclude this tab from the file count. Omit internal file set IDs and
comparison flags. Keep settings available if file access fails. Show counts
for older Host saves and when Host file access is denied. Keep partial-save
warnings visible above the diff.

Gate selection and file saves on administrator access or the delegated
[Host file permissions](../decisions/0016-host-file-access.md). Linked file
text also requires Stack Write, binding access and private file visibility.
Respect the executor's per-file write flag and Stack binding write permission.
Use the Web Editor's Compose schema, variable diagnostics and suggestions
for Host Compose files, including overrides. Select the schema by file role
with a scoped Monaco URI that omits the host path. Keep environment and
configuration attachments outside the Compose schema.
Highlight resolved Citadel bindings in Host Compose files using the Web Editor
rules. In expressions such as `${APP_MODE:-development}`, highlight only the
bound name. Refresh highlights when bindings change without rereading files.
Show **Deploy** or **Redeploy** once in both expanded and collapsed Stack
headers for every source. Keep the action disabled without Stack Execute and
Apply. Require Execute for lifecycle controls and drift reconciliation on
every selected Stack, including in row menus and bulk actions.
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
