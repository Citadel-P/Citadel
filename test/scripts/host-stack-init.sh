#!/bin/sh
# PID 1, disposable QEMU guest only.
test "$$" = 1 && test -f /executor && test -x /bin/busybox || exit 1
/bin/busybox --install -s /bin
export PATH=/usr/local/bin:/usr/bin:/bin:/sbin HOME=/root
trap 'poweroff -f' EXIT
set -eu
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
test ! -e /dev/sda
test ! -e /dev/vda
test ! -e /dev/nvme0n1
test "$(ls /sys/class/net)" = lo
mkdir -p /dev/pts /dev/shm
mount -t devpts devpts /dev/pts
mount -t tmpfs tmpfs /dev/shm
mount -t cgroup2 none /sys/fs/cgroup
mount -t tmpfs tmpfs /run
mount -t tmpfs tmpfs /var/lib
ip link set lo up
for dep in llc stp bridge veth; do
    [ ! -e "/$dep.ko" ] || insmod "/$dep.ko"
done
hostname guest
if [ "$(cat /executor)" = rootless ]; then
    # Allocate subordinate IDs only in the diskless guest. Never install
    # setuid helpers or change the runner's subuid and subgid databases.
    mkdir /app /tmp/operator
    chown 1000:1000 /app /tmp/operator
    chmod 1777 /tmp
    chmod 644 /executor /host-stack-boot.sh /host-stack-journey.sh
    echo 'operator:x:1000:1000:Test:/tmp/operator:/bin/sh' >> /etc/passwd
    echo 'operator:x:1000:' >> /etc/group
    echo 'operator:100000:65536' >/etc/subuid
    cp /etc/subuid /etc/subgid
    chmod 4755 /usr/bin/newuidmap /usr/bin/newgidmap
    export USER=operator HOME=/tmp/operator XDG_RUNTIME_DIR=/tmp/operator
    rootlesskit --version
    gosu operator rootlesskit --net=none --pidns --utsns --ipcns --port-driver=none /bin/sh -e <<'ROOTLESS'
test "$PPID" = 1
test -S "$ROOTLESSKIT_STATE_DIR/api.sock"
ip link set lo up
mount -t tmpfs -o size=1G tmpfs /run
mkdir /run/home
export HOME=/run/home DOCKER_HOST=unix:///run/docker.sock
echo '{}' >/run/daemon.json
dockerd --rootless --host="$DOCKER_HOST" --group=0 --config-file=/run/daemon.json \
    --exec-root=/run/dockerd --data-root=/run/testdata --pidfile=/run/host-test.pid \
    --storage-driver=vfs --bridge=none --iptables=false --ip6tables=false \
    --ip-forward=false --ip-masq=false >/run/docker.log 2>&1 &
for i in $(seq 1 50); do
    docker info >/dev/null 2>&1 && break
    sleep .2
done
docker info --format '{{json .SecurityOptions}}' | grep -q 'name=rootless'
echo 'Verified rootless Engine in the executor mount namespace'
touch /run/citadel-disposable-guest
exec /bin/sh -e /host-stack-boot.sh
ROOTLESS
    echo CITADEL_VM_OK
    exit 0
fi
driver=vfs
if [ -f /core.tar.gz ] || [ -f /agent.tar.gz ]; then
    # Avoid a full copy of every image layer in the diskless guest.
    grep -qw overlay /proc/filesystems || insmod /overlay.ko
    driver=overlay2
fi
dockerd --group=root --userland-proxy=false --storage-driver="$driver" --exec-root=/run/dockerd \
    --data-root=/var/lib/docker --bridge=none --iptables=false --ip6tables=false \
    --ip-forward=false --ip-masq=false >/run/docker.log 2>&1 &
for _ in $(seq 1 50); do
    docker info >/dev/null 2>&1 && break
    sleep .2
done
docker info >/dev/null 2>&1
touch /run/citadel-disposable-guest
if [ "$(cat /executor)" = probes ]; then
    /bin/sh -e /host-stack-guest.sh
    echo "HOST_JOURNEY_PASSED probes"
else
    /bin/sh -e /host-stack-boot.sh
fi
echo CITADEL_VM_OK
