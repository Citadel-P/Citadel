#!/usr/bin/env bash
# The fixture is a minimal, trusted Linux initramfs tree. No host filesystems,
# Docker endpoints, network, persistent disks or credentials enter the guest.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
umask 077
blocked() {
    echo "Blocked — $*" >&2
    exit 1
}
[[ "$(uname -s)" == Linux && "$(uname -m)" == x86_64 && -w /dev/kvm ]] || blocked "Linux x86_64 KVM is required"
[[ -d "${CITADEL_HOST_GUEST_ROOT:-}" && "$(realpath "$CITADEL_HOST_GUEST_ROOT")" != / ]] || blocked "Set CITADEL_HOST_GUEST_ROOT to the prepared disposable fixture"
[[ -f "${CITADEL_HOST_GUEST_KERNEL:-}" ]] || blocked "Set CITADEL_HOST_GUEST_KERNEL to its Linux kernel"
for tool in cargo jq strip qemu-system-x86_64 cpio; do
    command -v "$tool" >/dev/null || blocked "Install $tool"
done
for file in bin/busybox usr/bin/dockerd usr/bin/docker usr/bin/docker-registry usr/bin/jq usr/bin/curl usr/bin/openssl usr/libexec/docker/cli-plugins/docker-compose usr/local/bin/pg_ctl usr/local/bin/gosu; do
    [[ -x "$CITADEL_HOST_GUEST_ROOT/$file" ]] || blocked "Missing guest $file"
done
work=$(mktemp -d -t citadel-host-journey.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
export SQLX_OFFLINE=true
if [[ "$1" != --probes ]]; then
    cargo build --locked -p citadel-server -p citadel-agent
    target=$(cargo metadata --locked --format-version 1 --no-deps | jq -er .target_directory)
    # Overlay our built binaries and guest entry points after the fixture archive.
    mkdir -p "$work/root/usr/bin"
    chmod 755 "$work/root" "$work/root/usr" "$work/root/usr/bin"
    for exe in citadel-server citadel-agent; do
        strip -o "$work/root/usr/bin/$exe" "$target/debug/$exe"
        chmod 755 "$work/root/usr/bin/$exe"
    done
else
    mkdir -m 755 "$work/root"
fi
cp test/scripts/host-stack-{boot,journey,cli,review,guest}.sh "$work/root/"
for kind in CORE AGENT; do
    key=CITADEL_HOST_${kind}_ARCHIVE
    if [[ -n "${!key:-}" ]]; then
        [[ -s "${!key}" ]] || blocked "Missing $key"
        cp --reflink=auto "${!key}" "$work/${kind,,}.tar.gz"
    elif [[ "${1:-}" == --full ]]; then
        blocked "Set $key to the reviewed docker save archive. Use --binaries for component verification."
    fi
done
prepare_guest() {
    local mode=$1
    # Carry only the image actually executed by this guest.
    for image in core agent; do
        if [[ -f "$work/root/$image.tar.gz" ]]; then
            mv "$work/root/$image.tar.gz" "$work/"
        fi
    done
    case "$mode" in
        packaged) image=core ;;
        direct | edge) image=agent ;;
        native | probes | rootless) return 0 ;;
        *) blocked "Invalid guest mode" ;;
    esac
    if [[ -f "$work/$image.tar.gz" ]]; then
        mv "$work/$image.tar.gz" "$work/root/"
    fi
}
cp test/scripts/host-stack-init.sh "$work/root/init"
chmod 755 "$work/root/init"
(cd "$CITADEL_HOST_GUEST_ROOT" && find . -print0 | cpio --null --owner=0:0 -o -H newc) >"$work/base"
if [[ "${1:-}" == --browser ]]; then
    source test/scripts/host-stack-browser.sh
    exit 0
fi
modes=(native packaged direct edge)
if [[ "$1" == --rootless-journey ]]; then
    for tool in rootlesskit newuidmap newgidmap; do
        [[ -x "$CITADEL_HOST_GUEST_ROOT/usr/bin/$tool" ]] || blocked "Missing guest $tool"
    done
    modes=(rootless)
fi
if [[ "$1" == --probes || "$1" == --full || "$1" == --binaries ]]; then
    # Compile through the regular Cargo target. Select the integration test
    # by its target, never the first matching file in an old build directory.
    binary=$(cargo test --locked -p citadel-docker --test host_executor --no-run --message-format=json |
        jq -ser '[.[] | select(.target.name=="host_executor" and .executable!=null) | .executable] | if length==1 then .[0] else error("Expected one executor suite") end')
    mkdir -p "$work/probe/work/bin"
    # This archive's "." becomes the guest root. Keep it traversable by
    # UID 65532 while the host workspace itself stays private.
    chmod 755 "$work/probe" "$work/probe/work" "$work/probe/work/bin"
    strip -o "$work/probe/work/bin/host_executor" "$binary"
    chmod 755 "$work/probe/work/bin/host_executor"
    [[ -x "$CITADEL_HOST_GUEST_ROOT/work/usr/local/libexec/docker/cli-plugins/docker-compose" ]] || blocked "Missing packaged plugin in /work"
    if [[ "$1" != --probes ]]; then
        mirror=$(cargo test --locked -p citadel-docker --lib --no-run --message-format=json |
            jq -ser '[.[] | select(.target.name=="citadel_docker" and .executable!=null) | .executable] | if length==1 then .[0] else error("Expected one mirror suite") end')
        strip -o "$work/root/usr/bin/host_mirror" "$mirror"
        chmod 755 "$work/root/usr/bin/host_mirror"
    fi
    if [[ "$1" == --probes ]]; then modes=(probes); elif [[ "$1" == --full ]]; then modes=(probes "${modes[@]}"); fi
fi
# Bound concurrency by explicit operator choice. Each guest has its own
# diskless archive and output. All modes and all assertions remain mandatory.
jobs=${CITADEL_HOST_GUEST_JOBS:-1}
[[ "$jobs" == 1 || "$jobs" == 2 ]] || blocked "CITADEL_HOST_GUEST_JOBS must be 1 or 2"
failed=0
declare -A running=()
cleanup_guests() {
    local pid
    for pid in "${running[@]}"; do
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    done
    rm -rf -- "$work"
}
trap cleanup_guests EXIT
finish_guest() {
    local mode=$1 expected project
    if ! wait "${running[$mode]}" ||
        ! grep -q "^HOST_JOURNEY_PASSED $mode" "$work/$mode.result" ||
        ! grep -q '^CITADEL_VM_OK' "$work/$mode.result"; then
        echo "Failed Host journey on $mode" >&2
        failed=1
    fi
    if [[ "$mode" == probes ]]; then
        if [[ $(grep -c 'test result: ok. 1 passed; 0 failed; 0 ignored' "$work/$mode.result" || true) != 20 ]] ||
            ! grep -Fq 'test native_host_source_directories ... ok' "$work/$mode.result" ||
            ! grep -Fq 'Custom source directories, disk projections and alias rejection passed' "$work/$mode.result" ||
            ! grep -Fq 'Missing plugin disables model capabilities but retains discovery passed' "$work/$mode.result" ||
            ! grep -Fq 'Live nested mount and detached backing store denied across private projections passed' "$work/$mode.result"; then
            echo "Expected one native and nineteen packaged executor checks" >&2
            failed=1
        fi
    elif [[ "$mode" == rootless ]]; then
        for expected in 'Verified rootless Engine in the executor mount namespace' \
            'Non-administrator bind deployment blocked' 'Live read-only config and secret verified' \
            'Host first deployment and Strict admission passed' 'Verified no-op and duplicate operation passed'; do
            if ! grep -Fxq "$expected" <(tr -d '\r' <"$work/$mode.result"); then
                echo "Missing required case on $mode — $expected" >&2
                failed=1
            fi
        done
    else
        for expected in 'Host first deployment and Strict admission passed' 'Automatic import, exact-consent vetoes' \
            'Viewer, maintainer, approver, editor and read revocation passed' \
            'Read-only source deployment with independent consent passed' 'Independent revocations, detach without source' \
            'Stale vacancy review, zero dispatch' 'Pinned secret rotation and changed consumer veto passed' \
            'Generic Apply, rollback, PATCH, mixed control and deletion denied before dispatch passed' \
            'All services replaced on the same network passed' \
            'Revoked binding refused despite a valid Compose fallback passed' \
            'Strict pending membership denied Stack-only access and kept worker and Platform controls passed' \
            'Automatic pending membership denied Stack-only access and kept worker and Platform controls passed' \
            'Live replacement during permit delivery rejected before Compose dispatch passed' \
            'Historical command and running image mismatches refused passed' \
            'Bind-only single service entrypoint Apply and online Automatic turnover passed' \
            'Bind-only observed empty interval requires review passed' \
            'Settlement turnover kept the prior release Strict gate 2 passed' \
            'Settlement turnover kept the prior release Strict gate 3 passed' \
            'Settlement turnover kept the prior release Automatic gate 2 passed' \
            'Settlement turnover kept the prior release Automatic gate 3 passed' \
            'Full offline turnover held through two complete checks with the network exception passed' \
            'Published override, changed registry denial and renewed digest consent passed' \
            'CLI-first Strict review and one-off exclusion on reimport passed' \
            'CLI profile and environment default parity with unchanged IDs passed' \
            'CLI profile and environment none parity with unchanged IDs passed' \
            'Declined slot retained across recreation and refused Automatic until exact review passed' \
            'Repeated revocation of the previous grant left the new limits intact passed' \
            'Verified no-op and duplicate operation passed' \
            'Exact-ID pause, resume, stop, start and restart passed' \
            'Reviewed save, status lookup and unchanged runtime passed' \
            'Web replacement and rollback with pending disk revision passed' \
            'Late writer fenced and both versions preserved after audited resolution passed' \
            'Rollback with missing and invalid YAML and historical access review passed' \
            'Conditional repair of an invalid selected document passed' \
            'Live secret substitution denied and worker access preserved across restoration passed' \
            'Storage remediation and separate fresh membership review passed' \
            'Strict replacement, stale review rejection and two verified members passed' \
            'External edit and return detected by leased worker passed' \
            'Running and stopped reimport and Automatic CLI replacement with deployments off passed' \
            'Stack binding and deployment with independently enabled Automatic passed' \
            'Operator deployment with every required grant and three independent denials passed' \
            'Same tag with a different image denied and verified image readmitted passed' \
            'New service held the full batch with no expansion of limits passed' \
            'Constant-mtime dependency and final override changes blocked before dispatch passed' \
            'Stale binding review denied and logs, activity, snapshots and history free of canaries passed' \
            'Lost acknowledgement across two Core restarts blocked replay and removal passed' \
            'Observed shutdown, named volume continuity and approved new default network passed'; do
            if ! grep -Fq "$expected" "$work/$mode.result"; then
                echo "Missing required case on $mode — $expected" >&2
                failed=1
            fi
        done
        if [[ "$mode" == direct || "$mode" == edge ]] &&
            ! grep -Fq 'Guest Agent reconnected and rejected pre-disconnect consent passed' "$work/$mode.result"; then
            echo "Missing Agent session check on $mode" >&2
            failed=1
        fi
        for project in photos_test photos_next root_first root_last; do
            if ! grep -Fq "Private mirror and every native service hash matched for $project passed" "$work/$mode.result"; then
                echo "Missing private model comparison on $mode — $project" >&2
                failed=1
            fi
            if ! grep -Fq "CLI compatibility $project creation and label churn controls passed" "$work/$mode.result"; then
                echo "Missing CLI round trip on $mode — $project" >&2
                failed=1
            fi
        done
    fi
    grep -E 'passed|^CLI compatibility|^Final image|^Unexpected status|^HOST_JOURNEY_PASSED|^Guest |^CITADEL_VM_' "$work/$mode.result" || true
    unset 'running[$mode]'
    rm -- "$work/$mode.cpio"
}
for index in "${!modes[@]}"; do
    mode=${modes[index]}
    if ((index >= jobs)); then
        finish_guest "${modes[index - jobs]}"
    fi
    prepare_guest "$mode"
    echo "$mode" >"$work/root/executor"
    cp --reflink=auto "$work/base" "$work/$mode.cpio"
    (cd "$work/root" && find . -print0 | cpio --null --owner=0:0 -o -H newc) >>"$work/$mode.cpio"
    if [[ "$mode" == probes ]]; then
        (cd "$work/probe" && find . -print0 | cpio --null --owner=0:0 -o -H newc) >>"$work/$mode.cpio"
    fi
    echo "Testing Host on $mode"
    timeout 1200 qemu-system-x86_64 -machine pc,accel=kvm -cpu host -smp 2 -m 12288 -nodefaults \
        -display none -serial stdio -monitor none -nic none -no-reboot \
        -kernel "$CITADEL_HOST_GUEST_KERNEL" -append 'console=ttyS0 quiet panic=-1' \
        -initrd "$work/$mode.cpio" >"$work/$mode.result" 2>&1 &
    running[$mode]=$!
done
for prior in "${!running[@]}"; do
    finish_guest "$prior"
done
if [[ "${1:-}" == --full ]]; then
    source test/scripts/host-stack-browser.sh
fi
exit "$failed"
