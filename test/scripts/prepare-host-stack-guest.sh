#!/usr/bin/env bash
# Assemble a fresh diskless guest on a trusted Linux x86_64 runner.
# No Docker endpoint, active Postgres instance or persistent data is read.
set -euo pipefail
umask 022
blocked() {
    echo "Blocked — $*" >&2
    exit 1
}
[[ $(uname -m) == x86_64 && $(uname -s) == Linux ]] || blocked "Use an x86_64 Linux runner"
root=${CITADEL_HOST_GUEST_ROOT:?Set a new, empty fixture path}
pg=${CITADEL_HOST_PG_ROOT:?Set the path to the unpacked trusted PostgreSQL 19 Alpine image}
cli=${CITADEL_HOST_CLI_ROOT:?Set the path to the unpacked trusted Docker CLI and Compose packages}
registry=${CITADEL_HOST_REGISTRY:-/usr/bin/docker-registry}
release=${CITADEL_HOST_MODULE_RELEASE:-$(uname -r)}
plugin=usr/libexec/docker/cli-plugins/docker-compose
[[ -x $pg/usr/local/bin/initdb && -x $pg/usr/local/bin/gosu && -f $pg/lib/ld-musl-x86_64.so.1 ]] || blocked "PostgreSQL image files missing"
[[ -x $registry && -x $cli/$plugin && -x $cli/usr/bin/docker ]] || blocked "Docker client, registry or plugin missing"
[[ $("$cli/usr/bin/docker" --version) == 'Docker version 29.9.2,'* ]] || blocked "Require CLI 29.9.2"
[[ $("$cli/$plugin" version --short) == 5.6.1 ]] || blocked "Require Compose 5.6.1"
[[ $root == /* && ! -e $root && ! -L $root ]] || blocked "Set an absolute path that does not exist"
mkdir -m 755 -- "$root"
mkdir -p "$root"/{bin,sbin,lib,usr/bin,usr/lib,usr/local,dev,etc/ssl/certs,proc,sys/fs/cgroup,run,root,tmp,srv,var/lib,work}
install -m 755 /usr/bin/busybox "$root/bin/busybox"
if readelf -l "$root/bin/busybox" | grep -q INTERP; then blocked "Use a static BusyBox"; fi
ln -s busybox "$root/bin/sh"
ln -s /run "$root/var/run"
printf 'root:x:0:0:root:/root:/bin/sh\npostgres:x:70:70:PostgreSQL:/run/pg:/bin/sh\n' >"$root/etc/passwd"
printf 'root:x:0:\npostgres:x:70:\n' >"$root/etc/group"
printf '127.0.0.1 localhost\n' >"$root/etc/hosts"
install -m 644 /etc/ssl/certs/ca-certificates.crt "$root/etc/ssl/certs/"
cp -a "$pg"/usr/local/{bin,lib,share} "$root/usr/local/"
cp -a "$pg/usr/lib/." "$root/usr/lib/"
mkdir -p "$root/usr/share"
cp -a "$pg/usr/share/icu" "$pg/usr/share/zoneinfo" "$root/usr/share/"
cp -L "$pg/lib/ld-musl-x86_64.so.1" "$root/lib/"
# The CLI and executor live in separate namespaces. Both require the
# exact plugin under the distribution-specific trusted path.
install -Dm755 "$cli/$plugin" "$root/$plugin"
install -Dm755 "$cli/$plugin" "$root/work/usr/local/libexec/docker/cli-plugins/docker-compose"
extra=()
if [[ -n "${CITADEL_HOST_ROOTLESS_TOOLS:-}" ]]; then
    extra=("$CITADEL_HOST_ROOTLESS_TOOLS"/{rootlesskit,newuidmap,newgidmap})
fi
for exe in "${extra[@]}" /usr/bin/{containerd,containerd-shim-runc-v2,runc,dockerd,docker-proxy,curl,jq,openssl} "$cli/usr/bin/docker" "$registry"; do
    install -m755 "$exe" "$root/usr/bin/"
    dependencies=$(ldd "$exe" 2>&1 || :)
    if [[ $dependencies == *'not found'* ]]; then blocked "Missing libraries for $exe"; fi
    while read -r lib; do
        cp -L --parents "$lib" "$root/"
    done < <(awk '/=> \// {print $3} /^[[:space:]]*\// {print $1}' <<<"$dependencies")
done
for lib in libc.so.6 libgcc_s.so.1 libm.so.6 ld-linux-x86-64.so.2; do
    path=$(ldconfig -p | awk -v name="$lib" '$1==name && /x86-64/ && !seen++ {print $NF}')
    [[ -f $path ]] || blocked "Missing $lib"
    if [[ $lib == ld-linux-* ]]; then path=/lib64/$lib; fi
    cp -L --parents "$path" "$root/"
    cp -L --parents "$path" "$root/work/"
done
cp -a "$root/etc" "$root/work/"
for module in llc stp bridge veth overlay e1000; do
    source_path=$(modinfo -k "$release" -n "$module")
    target="$root/$module.ko"
    if [[ $module == e1000 ]]; then target="$root/net.ko"; fi
    case "$source_path" in
        *.ko.zst) zstd -qd -c "$source_path" >"$target" ;;
        *.ko.xz) xz -dc "$source_path" >"$target" ;;
        *.ko) cp "$source_path" "$target" ;;
        '(builtin)') [[ $module != e1000 ]] || blocked "Browser fixture expects modular e1000" ;;
        *) blocked "Missing $module for $release" ;;
    esac
done
echo "Prepared diskless guest for $release"
