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

Host files in Add Stack starts with a single absolute Compose path for
authorized administrators. Load on explicit submission. Show project and
service names, required and optional dependencies, access modes and missing
inputs. Use the same file tabs, editor toolbar, Monaco pane and variable
references as Web Editor. Request selected YAML only on an explicit
administrator load or shared project review. Show the original documents
read-only, in CLI order. Load a referenced config or [environment file](../decisions/0023-host-environment-tabs.md)
when the user selects its tab. Label files require **Reveal**. **Hide** and tab changes
cancel pending reads and discard the response. Apply the same controls
to approved inputs in the linked editor. Use the shared language detection
and read-only Monaco pane. Keep secrets protected and combine mount paths
and reviewed targets in one list. Clear private text and review
state on credential, access or selection changes, including draft restores.
Cancel pending document and comparison requests on access denial. Keep a
file-specific preview error on its tab without losing the link review.
Cancel superseded previews and import comparisons. Discard project choices
on access denial and allow only one pending comparison per selection.
Ignore replies from earlier selections. Check the reviewed YAML and ordered
dependency list against the preview, including optional file availability.
Never copy private text into drafts, query caches or link requests.
Preserve a linked document's unsaved edits by locking tab changes through
save, compare and recovery. A conflict opening another tab leaves the
current document usable. Keep the review action in
Host files directly below the preview. When the file declares mounts,
**Allow mounts and review** or **Allow mounts and use selection** explicitly
confirms the displayed access. Never infer consent from loading a file.
Changes require fresh review. Each load clears both mount consent and
Automatic membership consent. Initial linking and import have no browser
timer. Core rechecks the credential and project when saving. A duplicate Stack name keeps the
review so the user can rename and retry. Other conflicts at submission
clear the rejected review. Keep the path and image choices
for a fresh load, and ignore conflicts from earlier selections. Keep the
five-minute timeout when changing an existing link.
Allow switching sources until a Host selection is reviewed. Typing or
selecting a different project folder clears the previous folder’s overrides,
image bindings and consent. When a Host review expires or loses access, or
the selection changes, discard any pending import comparison and dismiss
its confirmation. Save the user-entered **Compose file on host** path in
the scoped Stack draft with its platform. Restoring it never reads the
file or restores approval. Keep the path during a temporary discovery
failure or outage. Clear it on a platform or source change, when
switching to shared directories, or when file access is denied.
Keep discovery results, additional paths, profiles, environment overrides
and review IDs in memory. Keep host paths out of URLs, mutation caches and
activities.
When a conflict identifies an unmanaged project, preserve the path in memory
for import and obtain fresh evidence.

Use the Stack FormBuilder schema and navigation for all three sources.
Reuse the registry picker and service-to-build mapping rows. For Host files,
offer only successful builds from the selected project and registry with a
published digest. Show a short digest alongside the tag to distinguish runs.
Pin the full digest for review and omit redeployment on build success.
Keep Host file selection, Container Registry, Build Images and review in
General. Use Advanced → Compose Settings for project overrides, profiles
and environment files. A registry change clears published image selections.
Changes to either require a new review. Keep image choices in memory and
send only reviewed registry and pinned build references with the Host spec.
Show Auto Update and Destroy as off and explain the limits on drift repairs
and deploy commands in the shared Advanced sections.

Use Stack actions for container controls in the header and row menu. For one
linked Stack with verified members, confirm the action and offer both Pause
and Resume because the project can have mixed container states. Use the
Stack header for deployment review and a single rollback dialog for all
rows on the Releases tab. Show bind warnings from the reviewed mount
flags, including Compose defaults, independently of the effect text.
Keep review credentials out of task payloads and shared mutation state.
Refresh rollback targets when the current Host release changes. Keep
receipt lookup available through a temporary release list failure, and
clear private review data on access denial. A tab change may cancel a
preview. A submitted operation still refreshes the Stack on completion.

Add Stack accepts either selection order. Before a platform is selected,
all three sources describe how they manage the stack. Choosing Host files
first limits the platform picker to compatible Linux Standalone hosts.
Choosing an incompatible platform first disables Host files and explains
the requirement. Fetch shared directories from the selected executor only
when Host files is selected or an existing host project is being imported.
Authorized operators use the shared picker directly. Administrators can
[load a single project](../decisions/0020-host-project-paths.md) even when
the executor has no shared directories. Platform Config neither requests
nor edits this list.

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
