#!/usr/bin/env bash
set -euo pipefail

# Isolated fixtures and mock tools only; never start containers or run Cargo.
script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
fixture="$(mktemp -d)"
trap 'rm -rf -- "$fixture"' EXIT
mkdir -p "$fixture/src/tools/dev" "$fixture/src/tools/build" "$fixture/.devcontainer"
cp "$script_dir/../../src/tools/dev/dev.sh" "$fixture/src/tools/dev/dev.sh"
printf '#!/usr/bin/env bash\nexit 0\n' > "$fixture/.devcontainer/clean-build-cache.sh"
cp "$script_dir/../../src/tools/build/with-version.sh" "$fixture/src/tools/build/"
# Version tooling is independently tested; this fixture preserves its exec boundary.
cat > "$fixture/src/tools/build/version.py" <<'PYTHON'
import os, sys
if sys.argv[1] == "install":
    sys.exit(0)
assert sys.argv[1:3] == ["exec", "--"]
os.environ.update(CITADEL_VERSION="fixture", CITADEL_INFORMATIONAL_VERSION="fixture+sha")
os.execvp(sys.argv[3], sys.argv[3:])
PYTHON
dev="$fixture/src/tools/dev/dev.sh"
env_file="$fixture/deploy/.env.development"
unset CITADEL_DATABASE_URL CITADEL_DOCKER_SOCKET CITADEL_DATA_ROOT CITADEL_SECRETS_ENCRYPTION_KEY
unset CITADEL_COMPOSE_PROFILE CITADEL_VERSION CITADEL_INFORMATIONAL_VERSION
export XDG_DATA_HOME="$fixture/data with spaces"
bash "$dev" configure
[[ "$(stat -c %a "$env_file")" == 600 ]]
[[ "$(bash "$dev" exec printenv CITADEL_DATA_ROOT)" == "$XDG_DATA_HOME/citadel-wsl" ]]
[[ "$(bash "$dev" exec printenv CITADEL_DATABASE_URL)" == postgres://citadel:citadel@127.0.0.1:15432/citadel ]]
[[ "$(bash "$dev" exec printenv CITADEL_SECRETS_ENCRYPTION_KEY)" == AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA= ]]
printf 'CUSTOM_VALUE=literal $(not-a-command)\r\n' >> "$env_file"
bash "$dev" configure
[[ "$(bash "$dev" exec printenv CUSTOM_VALUE)" == 'literal $(not-a-command)' ]]
printf 'invalid entry\n' >> "$env_file"
if bash "$dev" exec true >/dev/null 2>&1; then
  echo 'Invalid environment entry was accepted.' >&2; exit 1
fi
rm -- "$env_file"

# Inherited devcontainer settings must survive configuration generation.
CITADEL_DATABASE_URL=postgres://citadel:citadel@postgres:5432/citadel \
  CITADEL_DOCKER_SOCKET=/var/run/docker-host.sock \
  CITADEL_DATA_ROOT=/home/vscode/.local/share/citadel bash "$dev" configure
[[ "$(bash "$dev" exec printenv CITADEL_DATABASE_URL)" == postgres://citadel:citadel@postgres:5432/citadel ]]
[[ "$(bash "$dev" exec printenv CITADEL_DOCKER_SOCKET)" == /var/run/docker-host.sock ]]
[[ "$(bash "$dev" exec printenv DOCKER_HOST)" == unix:///var/run/docker-host.sock ]]
[[ "$(bash "$dev" exec printenv CITADEL_DATA_ROOT)" == /home/vscode/.local/share/citadel ]]

cargo() { echo 'Unexpected Cargo invocation' >&2; return 1; }
npm() { echo 'Unexpected npm invocation' >&2; return 1; }
node() { echo win32; }
docker() { echo 'Unexpected Docker invocation' >&2; return 1; }
export -f cargo npm node docker
if output="$(bash "$dev" prepare 2>&1)"; then exit 1; fi
[[ "$output" == *'Use Linux Node.js'* ]]

node() { echo linux; }
export -f node
printf 'CITADEL_DOCKER_SOCKET=%s/missing.sock\n' "$fixture" >> "$env_file"
if output="$(bash "$dev" prepare 2>&1)"; then exit 1; fi
[[ "$output" == *'Docker socket is unavailable'* ]]

# Exercise the WSL daemon guard on WSL with its existing socket. The Docker
# command is mocked, so no real daemon request or database mutation occurs.
if [[ ! -f /.dockerenv && -S /var/run/docker.sock ]] && grep -qi microsoft /proc/sys/kernel/osrelease; then
  export DEV_TEST_DOCKER_LOG="$fixture/docker.log"
  docker() {
    if [[ "$*" == *' info '* ]]; then echo Ubuntu; else printf '%s\n' "$*" >> "$DEV_TEST_DOCKER_LOG"; fi
  }
  export -f docker
  printf 'CITADEL_DOCKER_SOCKET=/var/run/docker.sock\nDOCKER_HOST=unix:///var/run/docker.sock\n' >> "$env_file"
  if output="$(bash "$dev" prepare 2>&1)"; then exit 1; fi
  [[ "$output" == *'separate Docker Engine'* && ! -f "$DEV_TEST_DOCKER_LOG" ]]
  printf 'CITADEL_DEV_ALLOW_NATIVE_DOCKER=true\nCITADEL_DATA_ROOT=%s/runtime\nCITADEL_DATABASE_URL=postgres://citadel:citadel@127.0.0.1:15432/citadel\n' "$fixture" >> "$env_file"
  bash "$dev" prepare
  [[ "$(cat "$DEV_TEST_DOCKER_LOG")" == *'--project-name citadel-wsl'*'up -d --wait --wait-timeout 90 postgres' ]]
  [[ "$(stat -c %a "$fixture/runtime")" == 700 ]]
  : > "$DEV_TEST_DOCKER_LOG"
  printf 'CITADEL_DATABASE_URL=postgres://custom/database\n' >> "$env_file"
  bash "$dev" prepare
  [[ ! -s "$DEV_TEST_DOCKER_LOG" ]]
fi

# Generate contracts before building the image. Never replace Core after a failed build.
if [[ ! -f /.dockerenv && -S /var/run/docker.sock ]]; then
  export DEV_TEST_DOCKER_LOG="$fixture/docker.log"
  printf 'CITADEL_DATABASE_URL=postgres://citadel:citadel@127.0.0.1:15432/citadel\nCITADEL_DOCKER_SOCKET=/var/run/docker.sock\nDOCKER_HOST=unix:///var/run/docker.sock\nCITADEL_DATA_ROOT=%s/runtime\n' "$fixture" > "$env_file"
  docker() {
    if [[ "$*" == *' info '* ]]; then echo 'Docker Desktop'; return; fi
    if [[ "$*" == *' build core' ]]; then
      [[ "$CITADEL_VERSION" == fixture && "$CITADEL_INFORMATIONAL_VERSION" == fixture+sha ]] || return 1
      [[ "${DEV_TEST_FAIL_BUILD:-false}" != true ]] || return 1
      printf 'profile=%s\n' "${CITADEL_COMPOSE_PROFILE:-release}" >> "$DEV_TEST_DOCKER_LOG"
    fi
    printf '%s\n' "$*" >> "$DEV_TEST_DOCKER_LOG"
  }
  export -f docker
  cat > "$fixture/src/tools/build/generate-api.sh" <<'EOF'
echo generate >> "$DEV_TEST_DOCKER_LOG"
EOF
  bash "$dev" compose-up
  [[ "$(cat "$DEV_TEST_DOCKER_LOG")" == *generate*profile=release*"-f $fixture/deploy/compose.development.yml build core"*--force-recreate* ]]
  : > "$DEV_TEST_DOCKER_LOG"
  CITADEL_COMPOSE_PROFILE=dev bash "$dev" compose-up
  [[ "$(cat "$DEV_TEST_DOCKER_LOG")" == *generate*profile=dev*' build core'*--force-recreate* ]]
  if CITADEL_COMPOSE_PROFILE=invalid bash "$dev" compose-up 2>/dev/null; then exit 1; fi
  : > "$DEV_TEST_DOCKER_LOG"
  if DEV_TEST_FAIL_BUILD=true bash "$dev" compose-up; then
    echo 'Compose continued after a failed build.' >&2; exit 1
  fi
  [[ "$(cat "$DEV_TEST_DOCKER_LOG")" != *'--force-recreate'* ]]
fi
echo 'Development environment tests passed.'
