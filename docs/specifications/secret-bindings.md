# Credentials and secret bindings

A credential stores a login or a decryption identity. A secret definition identifies
an encrypted local value or an external reference. A binding assigns a name to
a value in a scope. Several workloads can inherit one definition without
acquiring permission to read the provider login or reuse the definition elsewhere.

## Attaching a credential

Attaching a credential requires Write on the target and Read plus Use on the
credential. Choosing a new provider key also requires global Binding Write.
An operation through an existing association uses the target's permission
policy. For example, a Build can publish through a configured Registry
without exposing its login to the caller.

The [credential service](../../src/features/credentials/src/service.rs)
checks the row version on replacement. Editing metadata advances the row
version. Replacing the login also advances the material revision. A target
switching credentials changes its association version. These checks protect
different edits from overwriting one another.

### Reusable age identities for SOPS

A Stack uses one sealed credential for its SOPS dotenv documents. A credential
contains up to 32 native age identities or a 64 KiB keys file. New `SopsAge`
credentials use an empty `destination`. Creating one requires no resource lookup
or project inspection. A restriction sealed into an existing credential still
requires an exact source match, including after key rotation.

**Add Credential**, the list, filters and the detail view group **SOPS (age)**
under **Secret Provider**. The API retains the distinct `Sops` usage for file
decryption. The standalone form disables SOPS until Core reports it ready.
Standalone and inline imports save the same credential. Switching methods clears
private inputs and preserves the current draft version. A SOPS draft restores
the type and method without restoring identities. Choosing another keys file
clears the previous identity before the upload is read. An unavailable tool or
failed file read leaves Save disabled until a new key is supplied. Scalar Bindings, network
probes, backup secret selectors and scripts cannot use these identities.

The Stack, Deployment and Swarm Service binding dialogs check SOPS availability and load
credentials in parallel. The picker shows progress and stays disabled until
both checks succeed. Opening the picker alone never tests a credential.

A Deployment or independent Swarm Service accepts one encrypted dotenv through **Load .env**.
The editor opens the local upload in a separate read-only tab. Replacing
it accepts only SOPS input and leaves ordinary environment entries intact.
Browser drafts exclude the upload. Selecting the saved tab requests only the
current file revision. The editor keeps the preview outside the query cache
and drops it when the tab closes or the actor or revision changes.
[Deployments](../../src/features/deployments/src/service/sops.rs),
[Swarm Services](../../src/features/swarm-services/src/service/sops.rs) and Stacks use the same [file binding resolver](../../src/features/bindings/src/sops.rs),
[document checks](../../src/features/primitives/src/sops.rs) and
[PostgreSQL grant checks](../../src/infrastructure/adapters/src/persistence/postgres/bindings/sops.rs).
Decryption and the subsequent access check share a cancellable 30-second
deadline. The resolver checks the number of returned documents. A Stack
validates every document before replacing any encrypted input in memory.
A Deployment checks the credential revision again before
container removal and before sending the replacement to Docker.
The spec stores a sealed upload with a server-generated revision.
Deployment and Swarm Service views and activity snapshots omit both file content and storage envelope.
The private preview endpoint requires a personal account with workload
Write, Resource Bindings and Platform Read. It returns the original encrypted
upload with `Cache-Control: no-store` and rejects stale revisions. Preview
opens only the storage envelope and never invokes SOPS or reads the age key.
Deployment and Service activities show the connection state and opaque change markers
for the file and binding. The filename and credential ID stay out of activity.
Deployment resolution and credential recheck failures use the existing
configuration resolution alert. Runtime diagnostics mask overlapping values
against the original message before reporting or recording a failure.
Write with Resource Bindings and Platform Read permits upload and removal.
Testing and connecting require Credential Execute and Use. Test access returns
names and a material revision. Connection rechecks access against the saved
file and fences the revision inside the write transaction. Changing the file
clears the association. Disconnecting requires no tool or credential access.

The Stack file editor records a single SOPS selection. A Stack can save its
encrypted inputs before choosing an identity. **Bindings → Add Binding →
Encrypted environment file (SOPS)** connects one credential to all selected files.
Authorized users can always select the menu item. For a linked Host Stack,
the dialog reads the current file metadata on demand. With no saved selection,
it offers encrypted project and service environment inputs once per path,
including a newly added default `.env`. It excludes unused attachments and
never expands an existing approval. With no eligible inputs, it explains
how to add them for the current source and links to Config.
With a connected credential, it opens the existing editor without testing the key.
The Bindings table counts this association once under **Local** and **All**,
regardless of file count. The **Encrypted file** row supports **Edit**,
**Test access** and **Remove binding**. Bulk selection excludes this row.
Removal clears the credential, material revision and approval through the
versioned Stack patch. With the saved source and file mappings unchanged,
the transaction checks permissions and the Stack version without contacting
the Host or Git repository. Deployment waits for a new binding.
Existing Docker project imports select the credential during import to
verify ownership against the resolved Compose services.

An uploaded encrypted dotenv defaults to
project interpolation unless a service already uses that path. For Git uploads,
interpolation stays off if source usage is still unknown at upload time.
Replacing an upload preserves its scope. Selecting an age credential or
importing one from the picker requests one test for the selected inputs.
Opening Bindings lists the saved association without inspecting files.
Config offers SOPS mappings for missing required environment inputs. Optional
inputs, including the default Host `.env`, are offered only when an encrypted
file is detected or configured. Review exposes Compose's `required` flag
independently of whether a file is missing.
Restoring a draft or opening the file editor performs structural discovery only.
Changes to the source, credential material or tool invalidate the test.
Bindings saves a verified change through the versioned Stack patch, including
the current revision for Host files. There is no per-variable SOPS binding.

For an existing Stack, structural review returns `referencedNames` only for
project inputs when both the saved selection and its approved consumers
match. It includes only names already used in Compose. Full `names` still
requires an explicit access test. Web Editor and Host use the shared Compose
reference resolver and Monaco secret decoration. Service-only files stay out
of interpolation and explicit bindings keep their precedence.

The Stack selects the Git repository, verified Host project or Web Editor
Platform. Core authorizes the source on save and tests the selected files
before saving a credential association.
The [SOPS connector](../../src/infrastructure/adapters/src/connectors/secret_providers/sops.rs)
receives ciphertext, the key and a cancellation token. It holds a lease on the
verified executable and returns the documents in input order or a redacted error.
After successful verification, Stack deployment progress reports the number
of decrypted SOPS files and their total entry count. Count each selected
file once across project and service uses. Keep its paths, key names and
values out of this summary. Count direct bindings independently.

Testing or attaching a credential requires Credential Execute and Use, Stack
Write, Resource Bindings, private file access and source access. Importing
a new age key also requires Credential Write. The [Stack adapter](../../src/infrastructure/adapters/src/persistence/postgres/stacks/sops.rs)
locks the credential and checks the source, material revision and the caller's
current grants when saving a new association or changing its inputs. This
includes Git Platform moves even when the repository and approved services
stay the same. Script runs cannot connect or test an identity or manage the
SOPS executable. Executing a saved association
uses existing Stack permissions. Historical rollback opens the current
credential material for the selected release and can fail if a key was retired.

Linked resources use the saved Deployment or Swarm Service spec or current Stack release and respect resource visibility.
Deletion waits for active operations and fails for an attached identity.
Historical releases alone do not retain a credential.

## Resolving a workload reference

Suppose a Stack references `DB_PASSWORD`. A global binding exists, but the
Stack overrides it with a provider reference. The provider key is later deleted.

1. Select the local override before fetching values. Binding names are
   case-insensitive. Provider keys follow the exact provider reference.
2. Check the target's right to use the chosen definition. Knowing an ID or
   listing a binding is insufficient. Opening the Bindings page does not
   resolve provider values.
3. The [resolver](../../src/infrastructure/adapters/src/persistence/postgres/bindings/secret_resolver.rs)
   loads authorized source identities and revisions. It decrypts local values
   or batches remote reads by credential, deduplicating references. The batch
   deadline is 90 seconds. A shorter operation deadline can end the work sooner.
4. After I/O, reread the selected definitions, local values, use grants and
   provider connection settings, including the credential material revision.
   Reject a mismatch. The [workload resolver](../../src/infrastructure/adapters/src/persistence/postgres/bindings/workload.rs)
   also rechecks the effective bindings it loaded. These checks cover
   Citadel's records. An external value can rotate without changing them.
5. In this example the key is missing, so resolution fails. Neither the global
   binding, a Compose default nor a previously resolved value may replace it.
   An empty string returned successfully is distinct from a missing key.

A failed lookup can leave the previous workload running. The failed attempt
and the existing runtime have [separate outcomes](durable-operations.md).
Explicitly restoring inheritance changes the winner on the next apply.

## Provider scope and testing

**Add secret** starts with **Source**. For new bindings, the editor suggests
the provider key or saved secret name when it is a valid binding name.
Editing or clearing **Binding name** stops suggestions for that dialog.
Changing the source preserves existing binding names and inherited overrides.

| Method | Credential fixes | Reference selects |
| --- | --- | --- |
| Vault or OpenBao KV v2 | Base URL and mount | Relative record path, field and optional version |
| Infisical | Base URL, project ID and environment slug | Absolute folder and exact key |
| Doppler | Fixed service host, project and config | Exact key |

**Test connection** checks login behavior. A provider can restrict token
lookup, and Infisical can accept a valid login when the configured project
is wrong. **Test access** exercises the specific
reference. Neither check saves a value or guarantees a later deployment.
Infisical shares a login within a batch. Doppler verifies the returned project
and config on every filtered chunk. See the [provider readers](../../src/infrastructure/adapters/src/connectors/secret_providers/)
and [credential guide](../content/docs/resources/credentials.md).

## Rotation, delivery and recovery

- Rotating an Infisical or Doppler login preserves scope. Changing the
  destination or scope requires another credential and explicit reassignment.
- Remote rotation does not redeploy a running workload. Stack rollback resolves
  references again. The provider can return a different value, and separate
  reads do not constitute a point-in-time provider snapshot.
- Workload snapshots mask secret values. Keep plaintext, login material and
  provider responses out of logs, errors and Activities. Environment delivery
  still exposes the value to the receiving process and privileged Docker
  operators. Literal configuration has different visibility from a binding.
- A temporary creator grant for a Build or Backup Repository is consumed
  with the first attachment. Active and archived repository references
  restrict definition changes. Those restrictions cannot prevent external
  password rotation. Preserve repository access and the matching
  [field encryption key](../security/cryptographic-inventory/keys-and-recovery.md)
  independently.

## Regression coverage

[Reference validation](../../src/features/bindings/tests/provider_references.rs),
[scope and grant checks](../../src/infrastructure/adapters/tests/secret_use_authorization.rs)
and [provider fixtures](../../src/infrastructure/adapters/src/connectors/secret_providers/reader/tests.rs)
cover exact keys, revoked grants, response limits, redaction and batch cancellation.
See [Variables and secrets](../content/docs/guides/variables-and-secrets.md)
for workload syntax and rotation examples.
