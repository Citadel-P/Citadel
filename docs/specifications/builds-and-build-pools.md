# Builds and Build Pools

A Build Project describes how to produce an image. A run records a specific
attempt to do so. Publishing an image, selecting it for a consumer and
deploying that consumer are separate outcomes.

## Runner selection

| Target | Execution and access |
| --- | --- |
| Local Platform | Core prepares the context and uses the local Docker daemon. |
| Direct or Edge Platform | Core transfers the committed context to the selected Platform's Agent. |
| Build Pool | A dedicated inbound or pool-scoped Edge Agent uses the builder's Docker daemon. A pool connection does not authorize ordinary Platform management. |

Community supports pool configuration and testing as well as manual builds on
Platforms. Running through a pool requires Elastic Build Execution. A webhook
also requires Automated Operations. Self-managed VM pools support existing
hosts. Citadel does not provision EC2 instances. See [Build Pools](../content/docs/resources/build-pools.md).

## From queue to artifact

1. Reject a second active run for the same project. For a [webhook](gitops-and-automation.md),
   evaluate the source and relevant paths before queueing.
2. The [build service](../../src/features/builds/src/service/execution.rs)
   takes a preparation slot and claims work. Check execution entitlements
   again before dispatch. A previously queued pool job cannot acquire paid
   capacity after its capability expires.
3. Resolve the Git commit and validate the context and Dockerfile paths.
   Map secret IDs to authorized values for BuildKit. Keep sensitive input
   out of build arguments. A Dockerfile still controls what it writes into
   the image and logs.
4. Reserve the actual executor separately from preparation. The
   [admission contract](../../src/features/builds/src/admission.rs)
   distinguishes reservation, dispatch and cleanup. Target aliases cannot
   multiply the available capacity on a daemon.
5. The [executor](../../src/infrastructure/adapters/src/external/builds/executor.rs)
   builds and optionally pushes tags. Preserve the resolved revision, image
   references, available digest and bounded logs. A local-only image can
   disappear with the builder. Linked Deployment and Stack image sources
   require a published artifact.

## Consumer and failure boundaries

The [build completion queue](../../src/infrastructure/adapters/src/persistence/postgres/builds/completion.rs)
records pending consumer updates in the same transaction as build success.
Claiming a queued update changes the desired image only if the consumer still
references the project. The running image can lag behind.

Automatic deployment requires **Redeploy On Build** and Automated Operations.
The [consumer worker](../../src/server/src/workers/build_consumers.rs)
uses the expected resource version. For a Standalone Stack it selects only
the opted-in services. [Service-scoped Apply](../../src/infrastructure/adapters/src/persistence/postgres/stacks/apply.rs)
is unavailable for Swarm Stacks, which require a full Stack deployment.
A failed consumer apply is recorded independently and leaves the successful
build intact.

On cancellation, retain the attempt identity through cleanup. A timed-out
request cannot establish that the builder stopped. Follow
[durable recovery](durable-operations.md) before releasing uncertain capacity.

[Input tests](../../src/features/builds/src/tests.rs),
[attempt persistence](../../src/infrastructure/adapters/tests/build_execution/attempts.rs),
[operator recovery](../../src/infrastructure/adapters/tests/build_execution/operator_recovery.rs)
and [consumer tests](../../src/features/builds/src/jobs/completion/tests.rs)
cover the boundaries. The [build guide](../content/docs/resources/builds.md)
shows supported inputs and output selection.
