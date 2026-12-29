#!/bin/sh
# Fresh, local installation on Linux with rootful Docker. Run with sudo sh install.sh.
set -eu
umask 077
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export PATH
dir=/opt/citadel
stacks=/srv/citadel/stacks
source_url=https://raw.githubusercontent.com/Citadel-P/Citadel/main/deploy/install/docker-compose.yml
operations_url=https://github.com/Citadel-P/Citadel/blob/main/docs/content/docs/operations
# Regenerate after editing docker-compose.yml with python3 src/tools/dev/installer_checksum.py
compose_sha256=5c05ba50bb88dd5f63c2fd8c056c9459c778f2a8695e7ef045373478899d857c

fail() {
    printf 'Citadel: %s\n' "$1" >&2
    exit 1
}

# Use only the local Docker engine and the settings in the new installation.
local_docker() {
    env -i PATH="$PATH" HOME=/root docker --host unix:///var/run/docker.sock "$@"
}

install_citadel() {
    [ "$(uname -s)" = Linux ] || fail "This installer requires Linux."
    [ "$(id -u)" = 0 ] || fail "Run sudo sh install.sh."
    if [ -e "$dir" ] || [ -L "$dir" ]; then
        fail "$dir already exists. Your files were left untouched. See $operations_url/troubleshooting.mdx"
    fi
    if [ ! -d /opt ] || [ -L /opt ] || [ "$(stat -c %u /opt)" != 0 ] ||
        [ "$((0$(stat -c %a /opt) & 022))" != 0 ]; then
        fail "Use a root-owned /opt without group or public write access."
    fi
    for tool in curl openssl sha256sum docker; do
        command -v "$tool" >/dev/null || fail "Install $tool first."
    done
    cd /
    [ "$(local_docker info --format '{{.OSType}}')" = linux ] || fail "Start the local Linux Docker engine first."
    version=$(local_docker compose version --short) || fail "Install Docker Compose 2.30 or newer."
    version=${version#v}
    major=${version%%.*}
    minor=${version#*.}
    if ! { [ "$major" -gt 2 ] || { [ "$major" = 2 ] && [ "${minor%%.*}" -ge 30 ]; }; }; then
        fail "Docker Compose 2.30 or newer is required. Found $version."
    fi

    # A previous installation can survive outside /opt/citadel, even when stopped.
    containers=$(local_docker ps -aq --filter label=com.docker.compose.project=citadel)
    volumes=$(local_docker volume ls -q --filter 'name=^citadel_(postgres_data|citadel_data)$')
    [ -z "$containers$volumes" ] || fail "Found existing Citadel containers or data. Keep your original .env and follow $operations_url/upgrade-and-rollback.mdx"

    printf 'Downloading the Citadel Compose file...\n'
    compose=$(curl -q -fsSL --proto '=https' --max-time 60 "$source_url") || fail "Download failed. Check your internet connection and try again."
    digest=$(printf '%s\n' "$compose" | sha256sum)
    [ "${digest%% *}" = "$compose_sha256" ] || fail "Compose checksum mismatch. Download the latest installer and retry."
    password=$(openssl rand -hex 32) || fail "Could not generate the database password."
    [ "${#password}" = 64 ] || fail "Invalid password generator output."

    # Never adopt an existing project tree or follow links on a fresh install.
    for parent in /srv /srv/citadel; do
        if [ ! -e "$parent" ] && [ ! -L "$parent" ]; then
            mkdir -m 755 "$parent" || fail "Could not create $parent."
        fi
        if [ ! -d "$parent" ] || [ -L "$parent" ] || [ "$(stat -c %u "$parent")" != 0 ] ||
            [ "$((0$(stat -c %a "$parent") & 022))" != 0 ]; then
            fail "Use a root-owned $parent without group or public write access."
        fi
    done
    mkdir -m 700 "$stacks" || fail "Could not create a new $stacks. Existing files were left untouched."

    # Exclusive creation also guards against two simultaneous installers.
    mkdir -m 700 "$dir" || fail "Could not create $dir. No existing files were replaced."
    cd "$dir"
    printf '%s\n' "$compose" > docker-compose.yml
    printf 'PG_PASSWORD=%s\n' "$password" > .env
    printf '%s\n' 'CITADEL_STACK_HOST_ROOTS=[{"id":"default","hostPath":"/srv/citadel/stacks","executorPath":"/mnt/stack-roots/default","access":"readWrite"}]' >> .env
    unset password
    chmod 600 .env

    printf 'Starting Citadel and PostgreSQL. The first download can take a few minutes.\n'
    local_docker compose up -d --wait || fail "Startup failed. Keep $dir and its .env. See $operations_url/troubleshooting.mdx#citadel-will-not-open"
    printf 'Local Host Stack directory: %s\n' "$stacks"
    printf 'Open http://localhost:18000 on this machine to create your administrator account.\n'
}

install_citadel
