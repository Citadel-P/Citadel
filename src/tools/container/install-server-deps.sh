#!/bin/sh
# Runtime dependencies for the Alpine-based Core image.
set -eu

case "${TARGETARCH:-$(uname -m)}" in
  amd64|x86_64)
    archive=shoutrrr_linux_amd64_0.22.1.tar.gz
    checksum=c6621f7a34b631705e5e94d33056d6368901495835ad07166034b644a1d46d86
    ;;
  arm64|aarch64)
    archive=shoutrrr_linux_arm64v8_0.22.1.tar.gz
    checksum=f5198eacbc481552e169bb5d67cc9652d19c5494f06720832b0d85fc5eb368b4
    ;;
  *) echo "Unsupported architecture: ${TARGETARCH:-$(uname -m)}" >&2; exit 1 ;;
esac

# Apply fixes to packages inherited from the pinned Deno image too.
apk upgrade --no-cache
apk add --no-cache \
  bash ca-certificates cosign git openssh-client libedit lz4-libs zstd-libs krb5-libs libldap restic setpriv tini
apk add --no-cache --virtual .fetch-deps curl

archive_path=$(mktemp)
trap 'rm -f "$archive_path"' EXIT HUP INT TERM
curl --fail --location --silent --show-error \
  "https://github.com/nicholas-fedor/shoutrrr/releases/download/v0.22.1/$archive" \
  --output "$archive_path"
printf '%s  %s\n' "$checksum" "$archive_path" | sha256sum -c -
tar -xzf "$archive_path" -C /usr/local/bin shoutrrr
chmod 0755 /usr/local/bin/shoutrrr

# curl is used only to install Shoutrrr; keep the runtime image lean.
apk del --no-cache .fetch-deps

# Record the image's actual dependency versions. The Tools page can then read
# local metadata without launching Docker or contacting a registry.
mkdir -p /usr/local/share/citadel
record_version() {
  name=$1
  shift
  raw=$("$@" 2>&1)
  case "$name" in
    pg_dump|pg_restore|psql|createdb)
      printf '%s\n' "$raw" | grep -Eq "^$name \(PostgreSQL\) 19\.[0-9]+$"
      ;;
  esac
  printf '%s=%s\n' "$name" "$(printf '%s' "$raw" | tr '\n' ' ')"
}
{
  record_version 'Docker CLI' docker --version
  record_version Compose docker compose version
  record_version Buildx docker buildx version
  record_version Git git --version
  record_version OpenSSH ssh -V
  record_version Restic restic version
  record_version Deno deno --version
  record_version Cosign cosign version
  record_version Shoutrrr shoutrrr --version
  for tool in pg_dump pg_restore psql createdb; do
    record_version "$tool" "$tool" --version
  done
} > /usr/local/share/citadel/tool-versions
