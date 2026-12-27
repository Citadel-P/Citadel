#!/usr/bin/env bash
# Sourced only from test-host-stack-journey.sh inside its private workspace.
: "${work:?}" "${CITADEL_HOST_GUEST_KERNEL:?}" "${CITADEL_HOST_GUEST_ROOT:?}"
[[ -f "$CITADEL_HOST_GUEST_ROOT/net.ko" ]] || blocked "Provide the guest kernel's e1000 module as net.ko"
for tool in node openssl certutil; do command -v "$tool" >/dev/null || blocked "Install $tool"; done
[[ -x src/frontend/node_modules/.bin/vite && -d test/e2e/node_modules/@playwright/test ]] || blocked "Install frontend and Playwright dependencies"
browser_pid=
cleanup_browser() {
    if [[ -n "$browser_pid" ]]; then
        kill "$browser_pid" 2>/dev/null || true
        wait "$browser_pid" 2>/dev/null || true
    fi
    browser_pid=
}
trap 'cleanup_browser; rm -rf -- "$work"' EXIT
(
    cd src/frontend || exit 1
    VITE_API_BASE_URL='' VITE_CITADEL_BUILD_SHA=$(git rev-parse HEAD) ./node_modules/.bin/vite build --outDir "$work/root/wwwroot"
)
chmod -R a+rX "$work/root/wwwroot"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -noenc \
    -keyout "$work/root/ca.key" -out "$work/root/ca.pem" -days 1 -subj '/CN=Disposable Guest CA' \
    -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign,cRLSign' >/dev/null
# Chromium uses a fresh NSS store. Never install the CA on the developer machine.
mkdir -p "$work/home/.pki/nssdb"
certutil -N --empty-password -d "sql:$work/home/.pki/nssdb"
certutil -A -d "sql:$work/home/.pki/nssdb" -n guest -t 'C,,' -i "$work/root/ca.pem"
browser_path=${PLAYWRIGHT_BROWSERS_PATH:-$HOME/.cache/ms-playwright}
for mode in native packaged direct edge; do
    case "$mode" in
        native | packaged) platform=LocalGuest ;;
        direct) platform=DirectGuest ;;
        edge) platform=EdgeGuest ;;
    esac
    echo "Testing Host browser on $mode"
    prepare_guest "$mode"
    echo "$mode" >"$work/root/executor"
    openssl rand -base64 32 >"$work/root/browser-password"
    openssl rand -hex 30 >"$work/root/browser-reader"
    port=$(node -e 'const s=require("node:net").createServer().listen(0,"127.0.0.1",()=>{console.log(s.address().port);s.close()})')
    echo "$port" >"$work/root/browser-port"
    cp --reflink=auto "$work/base" "$work/guest"
    (cd "$work/root" && find . -print0 | cpio --null --owner=0:0 -o -H newc) >>"$work/guest"
    qemu-system-x86_64 -machine pc,accel=kvm -cpu host -smp 2 -m 12288 -nodefaults \
        -display none -serial stdio -monitor none -no-reboot \
        -netdev "user,id=browser,restrict=on,hostfwd=tcp:127.0.0.1:$port-:8020" -device e1000,netdev=browser,romfile= \
        -kernel "$CITADEL_HOST_GUEST_KERNEL" -append 'console=ttyS0 quiet panic=-1' \
        -initrd "$work/guest" >"$work/result" 2>&1 &
    browser_pid=$!
    for _ in {1..120}; do
        grep -q '^Guest ready for browser' "$work/result" && break
        kill -0 "$browser_pid" 2>/dev/null || break
        sleep 1
    done
    grep -q '^Guest ready for browser' "$work/result" || blocked "Guest browser setup failed on $mode"
    # Playwright's API requests use Node TLS, independent of Chromium's
    # per-test NSS store. Trust the same guest CA only in this test process.
    NODE_EXTRA_CA_CERTS="$work/root/ca.pem" PLAYWRIGHT_BROWSERS_PATH="$browser_path" HOME="$work/home" \
        timeout 300 node test/e2e/host-compose.mjs "$platform" "$work/root/browser-password" "$port" |
        tee "$work/$mode.browser"
    for expected in 'Browser link, separate approval and actual services passed' \
        'Browser stale review, retained draft, compare and revoked session passed' \
        'Browser held same-name replacement and discarded old logs while worker remained accessible passed' \
        'Browser save, update, mobile rollback and stop managing passed' \
        'Browser occupied Add Stack preserved the Host selection and offered import passed' \
        'Browser trusted origin and cross-origin refusals passed' \
        'Browser running and stopped import and Created services passed'; do
        if ! grep -Fxq "$expected" "$work/$mode.browser"; then
            echo "Missing browser case on $mode — $expected" >&2
            exit 1
        fi
    done
    cleanup_browser
done
