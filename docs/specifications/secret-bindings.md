# Credentials and secret bindings

A credential authenticates to a destination. A secret definition identifies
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
and config on every filtered chunk. See the [provider readers](../../src/infrastructure/adapters/src/connectors/secret_providers/reader.rs)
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
