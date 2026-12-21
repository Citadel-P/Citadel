# Release publication and recovery

The annotated product tag and Nerdbank.GitVersioning resolver remain authoritative.
Agent images are verified and signed before Core promotion. Existing acceptance,
current-pair runtime, registry and Pages gates still apply. Stable images publish to GHCR
and Docker Hub; development images retain the existing GHCR-only policy.

## Notes and public files

`src/tools/release/git-cliff-pin.json` pins the git-cliff version and archive SHA256.
`cliff.toml` groups features, fixes, performance and improvements, filtering ordinary
CI, dependencies, tests, documentation and maintenance. Breaking changes bypass
these filters. Direct, squash and merge commits are supported; matching merge titles
are deduplicated. Nonconventional/unclassified or obviously vague messages appear
in `release-review.json` and the workflow summary for maintainer review. This is a
review warning, not a new manual approval gate. Unclassified changes remain visible
under “Other changes”; explicit breaking footers are preserved even on these commits.

Notes are generated from the exact tagged SHA, never the runner's later HEAD.
Stable releases compare against the highest preceding reachable stable tag.
Development releases compare against the preceding reachable stable/development tag.
Intermediate development tags do not split stable notes. A first release includes
its reachable history. Preview notes before pushing an annotated local release tag:

```bash
python3 src/tools/release/notes.py install
DOCS_SITE_URL=https://docs.citadelplane.com python3 src/tools/release/notes.py generate \
  --metadata /path/to/resolved-version.json --directory /tmp/release-notes
```

The public release has two uploaded files: `release-manifest.json` and `SHA256SUMS`.
Deployment jobs read and verify this public manifest with their existing read-only
tokens; they do not need access to recovery drafts.
The manifest lists immutable image references, verified signature checkpoints, architectures and the existing cosign certificate identity/issuer. GitHub additionally
supplies its standard source archives. Notes link installation/upgrade documentation
and versioned images. The public draft is exposed only after images, signatures,
aliases, documentation and public attachment checks succeed. Registry copies cannot
be transactional across providers; the existing journal resumes partial publication.
The GitHub release page is the final user-facing completion signal.

## Image signature checks

Before moving aliases, the publisher verifies each signed digest with Cosign.
The certificate identity always uses the exact spelling `Citadel-P/Citadel`.
Recovery checks the saved workflow identity against the repository and tag.
Before retrying promotion, it also compares each journaled signing digest with
the image index in the corresponding checksum-verified OCI archive.
Both the publisher and Core require one verified `cosign container image signature`
claim containing the expected repository and manifest digest together.
For Docker Hub only, the publisher accepts `index.docker.io` as the registry
spelling of `docker.io`. Core verifies GHCR images.

The Core `verify-update-release` diagnostic independently checks the published
manifest and runs Cosign against the exact Core digest with the expected
`Citadel-P/Citadel/.github/workflows/ci.yml@refs/tags/vVERSION` certificate identity
and GitHub Actions OIDC issuer. Its trust checks follow
[Cosign's identity-based verification](https://docs.sigstore.dev/cosign/verifying/verify/).
The manifest's signature checkpoints are publication receipts, not a substitute
for this verification. The shared stable/development fixtures under
`test/release/fixtures/` are checked against the publisher's actual output and
consumed by Rust tests. No source-to-target upgrade eligibility is implied by
a valid image signature.

Before changing Cosign versions, trust roots or signing policy, record
`cosign version` in the CI environment and the built Core image. Verify retained
releases and a signed candidate with both tools using the exact workflow identity,
issuer and digest. Confirm that a different workflow tag, issuer or unsigned
digest fails. See the [last interoperability check](security/cryptographic-inventory/migration.md#release-and-license-signing).

## Candidate checks and timing

Agent lint and unit tests run alongside the native amd64 and arm64 image builds.
Each build uploads one Core and Agent pair. Three isolated runners per architecture
load that pair and check runtime tools and registration, Direct/Edge and Swarm
behavior, and the upgrade lifecycle in parallel. Each runner verifies the embedded
identity and hashes the archives before and after testing. The final candidate job
requires all suites to agree on the images, architecture, metadata and upgrade
descriptor. Only that job produces accepted candidate evidence.

Main builds populate the compilation caches. Tag builds restore them and skip
exporting tag-specific Docker and candidate compilation caches. A cache miss
still runs the same build and checks.

The **Release timing** summary lists the latest result and duration of each job.
Elapsed time spans the first job start through the last finish, including gaps
between retries. Parallel job durations overlap.

Candidate acceptance verifies the loaded image's config digest against the original
OCI archive. When Docker's containerd image store reports a manifest digest as the
image ID, acceptance exports that immutable image ID and hashes the actual config
bytes; matching labels alone cannot establish artifact identity.

Candidate evidence records Core's `upgrade-descriptor-json` output.
Acceptance runs it without network access on each architecture and compares its
version, migration catalog and digest, installer/update/Agent protocols with
the tagged build contract. Promotion rejects missing or mismatched evidence.
The catalog digest covers the exact embedded `migrations.json` bytes; Core first
validates the SQL checksums referenced by that catalog. It does not describe the
current state of any installed database.

`release-manifest.json` includes the accepted `upgradeDescriptor` when present in
the retained evidence. Retries preserve those bytes and never derive a replacement
descriptor from a later checkout. Existing retained publications without descriptor
evidence keep their original attachment format. A public descriptor is only metadata:
an updater must read the descriptor from the verified image before trusting it.
Each candidate also runs the disposable installer registration test, including
host utility execution and explicit registration refresh after Core recreation.
Promotion requires that check on both architectures. Candidate acceptance also
runs the disposable update lifecycle test: normal replacement, a crash during
final ownership release, and checkpoint recovery into a fresh database. The
test-only executable shares Core's lifecycle but substitutes its release catalog;
it is marked unpublishable and never replaces the accepted candidate archive.
This validates lifecycle behavior without needing to publish a test release.

Upgrade compatibility is automatic: the signed descriptor embeds the build's
migration catalog and Agent protocol, with no release-version allowlist. Review
requires a newer release in the same channel and architecture, matching installer
and update protocols, and an unchanged migration prefix. Registered Agents require
the target to retain the source Core's Agent protocol. The helper repeats these
checks before shutdown, and target startup validates the live migration journal
before applying migrations. Existing signature, checkpoint and recovery gates remain.

An installed updater that requires the former source allowlist needs a manual
upgrade to the current updater; see the [upgrade guide](content/docs/operations/upgrade-and-rollback.mdx).
Published images and their embedded metadata are immutable.

## Retention and retries

**Thirty-day Actions retention is not a durable recovery policy.** Actions artifacts
remain 30-day transfer/fallback copies. The workflow first reserves
an internal draft named `citadel-recovery/vVERSION`, binding the tagged revision,
and original Actions run. It never publishes this draft or
creates an internal Git tag. It uses the existing repository and GitHub token;
reservation and artifact-producing jobs need `contents: write` for release assets.
Publication mutations additionally require the validated annotated-tag push context.
The separate cleanup command can run manually, after verifying completed publication.

Accepted candidate archives, acceptance evidence and documentation are copied into
this draft, with a checksum inventory recorded before upload and verified afterward.
Promotion retains deterministic multi-architecture archives, frozen notes/review and
append-only publication journals there too. **Keep these drafts while publication is
incomplete, including failed runs.** After the product release becomes public, the
publisher verifies its manifest, checksum, metadata, image digests and signature
checkpoints against the completed journal, then deletes only the internal draft.
The public manifest becomes the permanent completion record for deployments. Image digests and registry signatures remain intact.
Repository writers can see incomplete drafts; public visitors see product releases.

A cleanup failure leaves the public release intact and fails the publication job.
Use **Re-run all jobs** with this workflow to verify the completed manifest and retry cleanup;
completed releases skip candidate builds, validation and publication jobs. Their
deployment job can still run against the published digests. The standalone `recover`
command refuses to rebuild a completed release. A corrupted or missing completion
record stops the retry instead of accepting replacement binaries.

Rerun the original workflow after a failure. Accepted bytes are downloaded and hashed;
no accepted image is rebuilt. Once durable retention finishes, recovery no longer
requires Actions artifacts. A partial retention upload can use only the original
run's artifacts, with the already-recorded hashes. Missing, expired or changed bytes
stop publication. A different workflow run cannot build replacements for an existing
reservation. If reservation creation itself was interrupted, or accepted bytes were
lost before durable upload, inspect and recover the original inputs manually; do not
clear the reservation or replace a product tag to force a rebuild.

If Pages publication fails, retry the failed job in the original run. It restores
the verified documentation and uses a temporary `github-pages-<attempt>` upload.
Deployment waits for exactly one matching, unexpired upload with the returned ID.
Earlier attempts can expire normally. A timeout or mismatch blocks finalization.

Existing public journals remain readable in place. Completed historical releases are
not edited, stripped of assets or republished by retries. The global publication lock,
exact image digest checks and non-regressing aliases remain in force. New public
uploads never use `--clobber`; a conflicting attachment fails rather than overwrites.

To clean up a completed release left by an earlier publisher, use its exact resolved
metadata (the `metadata` object in its public `release-manifest.json`):

```bash
python3 src/tools/release/release.py cleanup --repository Citadel-P/Citadel \
  --metadata /path/to/resolved-version.json --directory /tmp/release-cleanup
# After reviewing the dry-run result, repeat with --apply.
```

Cleanup is idempotent and refuses unpublished releases, incomplete journals and
mismatched provenance. It never deletes product releases, Git tags or registry
images. Older tagged workflows retain their original code; after cleanup, use the
current publisher for any further publication checks instead of rerunning their
old recovery logic. Legacy releases with public journals remain unchanged.

Publication recovery is separate from installation recovery. Users must back up
their control-plane state, keys and application data before an upgrade; GitHub
release files contain no installation data. Follow the
[upgrade and rollback guide](content/docs/operations/upgrade-and-rollback.mdx).

## Owner checklist for the v0.1.11 demo and preview

The v0.1.11 catalog replaces the unpublished baseline. Old databases and old
checkpoints cannot be used with v0.1.11. Keep their original binaries available.
The deployment job checks the published catalog against the release checkout and
the PostgreSQL journal before replacing Core. It also checks that a migrated database
has update state and that no instance update owns the installation. An empty database
is valid only for a new, unregistered deployment. Treat incompatible state or
unavailable inspection as a blocked deployment. Never edit the journal to bypass
the check. Later schema changes use append-only migrations.

- [ ] Before merging, pause the affected channels with `CITADEL_DEMO_DEPLOY_ENABLED`
      and `CITADEL_PREVIEW_DEPLOY_ENABLED`. Check for deployments already running.
- [ ] Preserve the old installation, pinned images, database backup, application
      volumes, keys and registration state. Inventory demo users, permissions,
      platforms, workloads, Agent enrollment and showcase settings.
- [ ] Provision v0.1.11 on independent storage with a distinct Compose project
      and separate registration state. Keep setup private until the demo account
      and read-only restrictions are verified. Only one installation may reconcile
      the live workloads at a time.
- [ ] Verify login, demo restrictions, Agents, dashboards, public health and
      recovery before routing traffic. To roll back, return traffic and workload
      ownership to the preserved installation with its original database and
      compatible binaries.
- [ ] Point automation at the verified installation and re-enable only the
      intended deployment channels.
