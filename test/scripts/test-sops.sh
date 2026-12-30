#!/usr/bin/env bash
# Supply the preloaded disposable daemon explicitly. Never use a default Docker context.
set -euo pipefail
umask 077
: "${CITADEL_RUNTIME_DOCKER_SOCKET:?Set the disposable daemon socket}"
: "${CITADEL_TEST_SOPS_BINARY:?Set the local pinned SOPS binary path}"
socket=$(realpath "$CITADEL_RUNTIME_DOCKER_SOCKET")
[[ -S $socket && $socket != /run/docker.sock && $DOCKER_HOST == "unix://$CITADEL_RUNTIME_DOCKER_SOCKET" ]]
unset DOCKER_CONTEXT
docker image inspect busybox:1.37.0 >/dev/null

root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export CITADEL_DATA_ROOT="$root/data" CITADEL_TEST_SOPS_FIXTURE="$root"
mkdir -p "$CITADEL_DATA_ROOT/tools"
sops="$CITADEL_DATA_ROOT/tools/sops"
install -m 500 "$CITADEL_TEST_SOPS_BINARY" "$sops"
case $(uname -m) in
  x86_64) arch=amd64 ;;
  aarch64) arch=arm64 ;;
  *) exit 1 ;;
esac
pin=$(awk -v arch="$arch" '$2 == arch {print $4}' src/infrastructure/adapters/src/external/sops/pins.txt)
printf '%s  %s\n' "$pin" "$sops" | sha256sum --check --status
age-keygen -o "$root/sample.key" 2>/dev/null
recipient=$(age-keygen -y "$root/sample.key")
encrypt_fixture() {
  "$sops" encrypt --input-type dotenv --output-type dotenv --age "$recipient" /dev/stdin
}
printf 'APP_TOKEN=synthetic-test\nPLAIN_unencrypted=ordinary\nEMPTY=\n' | encrypt_fixture >"$root/file.env"
for rev in A B; do
  printf 'DB_PASSWORD=synthetic-%s\n' "$rev" | encrypt_fixture >"$root/$rev.env"
done
printf "API_TOKEN='synthetic-service'\nMODE=from-file\n" | encrypt_fixture >"$root/service.env"
SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --lib sops -- --include-ignored --test-threads=1
if [[ -n ${CITADEL_TEST_SOPS_DATABASE_URL:-} ]]; then
  SQLX_OFFLINE=true CITADEL_WORKLOAD_DATABASE_URL="$CITADEL_TEST_SOPS_DATABASE_URL" \
    cargo test --locked -p citadel-server --test deployments_http \
    deployment_endpoints_enforce_auth_and_persist_the_crud_lifecycle -- --ignored --exact
  SQLX_OFFLINE=true CITADEL_WORKLOAD_DATABASE_URL="$CITADEL_TEST_SOPS_DATABASE_URL" \
    cargo test --locked -p citadel-server --test swarm_services_http \
    managed_swarm_service_endpoints_enforce_auth_and_persist_lifecycle -- --ignored --exact
  SQLX_OFFLINE=true CITADEL_WORKLOAD_DATABASE_URL="$CITADEL_TEST_SOPS_DATABASE_URL" \
    cargo test --locked -p citadel-server --test stacks_http \
    stack_endpoints_enforce_auth_and_persist_apply_release_and_delete -- --ignored --exact
fi
