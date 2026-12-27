#!/bin/sh
# PID 1 invokes this inside an isolated disposable initramfs guest.
# The complete filesystem and Engine vanish on poweroff.
set -eu
test "$PPID" = 1
test -x /work/bin/host_executor
test -e /run/citadel-disposable-guest
test ! -e /srv/compose
test ! -e /run/image
test ! -e /dev/vda
test ! -e /dev/sda
test ! -e /dev/nvme0n1
test "$(ls /sys/class/net)" = lo
unset DOCKER_CONTEXT DOCKER_TLS_VERIFY DOCKER_CERT_PATH
export DOCKER_HOST=unix:///run/docker.sock
test "$(docker version --format '{{.Client.Version}}')" = 29.9.2
test "$(docker compose version --short)" = 5.6.1
test -z "$(docker ps -aq)"
test -z "$(docker image ls -q)"
test -z "$(docker volume ls -q)"
docker version --format '{{.Client.Version}} / {{.Server.Version}}'
docker compose version --short
mkdir -p /run/image/bin
cp /bin/busybox /run/image/bin/
tar cf - -C /run/image . | docker import - host-source:fixture
mkdir -p /srv/compose/photos
printf 'services:\n  web:\n    image: guest-only\n' >/srv/compose/photos/compose.yaml
chmod 755 /srv/compose /srv/compose/photos
chmod 644 /srv/compose/photos/compose.yaml
mkdir -p /run/image/tmp
chmod 1777 /run/image/tmp
cp -a /work/. /run/image/
chown -R 0:0 /run/image/usr
chmod -R go-w /run/image/usr
tar cf - -C /run/image . | docker import - citadel-host-test:1
CITADEL_TEST_HOST_DAEMON=$(docker info --format '{{.ID}}')
export CITADEL_TEST_HOST_DAEMON
gid=$(stat -c %g /run/docker.sock)
probe() {
    output=$(docker run --rm --user 65532:65532 --group-add "$gid" --network none --mount type=bind,src=/,dst=/host,readonly --mount type=bind,src=/var/run/docker.sock,dst=/var/run/docker.sock -e CITADEL_TEST_HOST_DAEMON -e CITADEL_TEST_HOST_DENIALS -e CITADEL_TEST_HOST_SYSTEM -e CITADEL_TEST_HOST_BARRIERS -e CITADEL_STACK_HOST_ROOTS -e CITADEL_TEST_HOST_BOUND -e CITADEL_TEST_HOST_ROLLOUT -e CITADEL_TEST_HOST_LAUNCH -e CITADEL_TEST_HOST_WRITE -e CITADEL_TEST_HOST_RUNNING -e CITADEL_TEST_HOST_REFUSE "$@" citadel-host-test:1 /bin/host_executor --ignored --exact packaged_host_source_mapping --nocapture) || {
        echo "$output"
        exit 1
    }
    echo "$output"
    echo "$output" | grep -q "test result: ok. 1 passed; 0 failed; 0 ignored"
}
# Verify an ordinary application directory, a user-owned tree and a
# separate filesystem through both read-only and writable projections.
mkdir -p /opt/stacks /home/alex/docker /mnt/storage
mount -t tmpfs -o size=32m,mode=755 tmpfs /mnt/storage
mkdir /mnt/storage/compose
for root in /opt/stacks /home/alex/docker /mnt/storage/compose; do
    cp -a /srv/compose/photos "$root/"
    export CITADEL_STACK_HOST_ROOTS="[{\"id\":\"apps\",\"hostPath\":\"$root\",\"executorPath\":\"/host$root\",\"access\":\"read\"}]"
    probe
done
export CITADEL_STACK_HOST_ROOTS='[
    {"id":"home","hostPath":"/home/alex/docker","executorPath":"/home/alex/docker"},
    {"id":"apps","hostPath":"/opt/stacks","executorPath":"/opt/stacks","access":"read"},
    {"id":"disk","hostPath":"/mnt/storage/compose","executorPath":"/mnt/storage/compose","access":"read"}
]'
/work/bin/host_executor --ignored --exact native_host_source_directories --nocapture
mkdir -m 700 /mnt/storage/compose/.citadel-recovery
chown -R 65532:65532 /mnt/storage/compose
export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/mnt/storage/compose","executorPath":"/mnt/stack-roots/apps","access":"readWrite"}]'
probe -e CITADEL_TEST_HOST_WRITE=1 -v /mnt/storage/compose:/mnt/stack-roots/apps:rw
grep -q guest-only /mnt/storage/compose/.citadel-recovery/*/exchange
mkdir /opt/alias
mount --bind /srv/compose /opt/alias
export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/opt/alias","executorPath":"/host/opt/alias","access":"read"}]'
probe -e CITADEL_TEST_HOST_REFUSE=1
umount /opt/alias
echo 'Custom source directories, disk projections and alias rejection passed'
export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/srv/compose","executorPath":"/host/srv/compose","access":"read"}]'
probe
# H21. A verified root still allows discovery without a trusted plugin.
# The same executor must no longer advertise import, editing or deployment.
mkdir -m 755 /run/no-plugins
probe -e CITADEL_TEST_NO_PLUGIN=1 -v /run/no-plugins:/usr/local/libexec/docker/cli-plugins:ro
echo 'Missing plugin disables model capabilities but retains discovery passed'
export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/srv/compose","executorPath":"/mnt/stack-roots/apps","access":"readWrite"}]'
mkdir /srv/compose/.citadel-recovery
chmod 700 /srv/compose/.citadel-recovery
chown -R 65532:65532 /srv/compose
export CITADEL_TEST_HOST_WRITE=1
probe -v /srv/compose:/mnt/stack-roots/apps:rw
test "$(stat -c '%u:%g:%a' /srv/compose/photos/compose.yaml)" = "65532:65532:644"
grep -q guest-only /srv/compose/.citadel-recovery/*/exchange
unset CITADEL_TEST_HOST_WRITE
export CITADEL_TEST_HOST_REFUSE=1
probe
probe -v /srv/compose:/mnt/stack-roots/apps:ro
probe -v /srv/compose/photos:/mnt/stack-roots/apps:rw
unset CITADEL_TEST_HOST_REFUSE
export CITADEL_TEST_HOST_RUNNING=1
# Exercise actual Host Apply and rollback with home-directory data grants.
chown -R 65532:65532 /home/alex/docker
cd /home/alex/docker/photos
mkdir data
printf readonly >NOTICE
chmod 644 NOTICE
chown 65532:65532 NOTICE
# Leave the fallback directory in place beneath a separate approved disk.
mkdir -p /srv/citadel-data/apps/photos/archive
mount -t tmpfs -o size=1m,mode=755 tmpfs /srv/citadel-data
mkdir -p /srv/citadel-data/apps/photos/archive
chmod 755 /srv /srv/citadel-data /srv/citadel-data/apps /srv/citadel-data/apps/photos
chown 0:0 /srv /srv/citadel-data /srv/citadel-data/apps /srv/citadel-data/apps/photos
echo outside >/srv/citadel-data/apps/photos/archive/marker
chown 65532:65532 data
export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/home/alex/docker","executorPath":"/mnt/stack-roots/apps","access":"readWrite","dataSources":[{"projectDirectory":"photos","path":"data","kind":"directory","access":"readWrite"},{"projectDirectory":"photos","path":"/srv/citadel-data/apps/photos/archive","kind":"directory","access":"read"}]}]'
CITADEL_STACK_HOST_ROOTS="$(echo "$CITADEL_STACK_HOST_ROOTS" | jq -Mc --arg disk "$(stat -c '%d:%i' /srv/citadel-data)" '
    .[0].dataSources[1].storageIdentity=$disk |
    .[0].dataSources+=[{projectDirectory:"photos",path:"NOTICE",kind:"file",access:"read"}]')"
cat >compose.yaml <<'YAML'
services:
  web:
    image: host-source:fixture
    command: [/bin/busybox, sleep, '300']
    stop_grace_period: 1s
    pull_policy: never
    network_mode: none
    environment:
      REV: one
    volumes:
      - ./data:/data
      - ./NOTICE:/notice:ro
      - /srv/citadel-data/apps/photos/archive:/archive:ro
  worker:
    image: host-source:fixture
    command: [/bin/busybox, sleep, '300']
    stop_grace_period: 1s
    pull_policy: never
    network_mode: none
    volumes:
      - state:/state
volumes:
  state: {}
YAML
docker compose -p photos up -d --no-build
test "$(docker exec photos-web-1 /bin/busybox cat /archive/marker)" = outside
if docker exec photos-web-1 /bin/busybox touch /archive/denied; then exit 1; fi
first=$(docker inspect --format '{{.Id}} {{.State.StartedAt}}' photos-web-1 photos-worker-1)
docker compose -p photos up -d --no-build
test "$(docker inspect --format '{{.Id}} {{.State.StartedAt}}' photos-web-1 photos-worker-1)" = "$first"
docker compose -p photos stop -t 0 worker
facts() { docker inspect --format '{{.Id}} {{.State.StartedAt}} {{.RestartCount}}' photos-web-1 photos-worker-1; }
initial="$(facts)"
echo
probe -v /home/alex/docker:/mnt/stack-roots/apps:rw
test "$(facts)" = "$initial"

export CITADEL_TEST_HOST_LAUNCH=1
docker compose -p photos up -d --no-build
initial="$(facts)"
volume=$(docker volume inspect photos_state)
probe -v /home/alex/docker:/mnt/stack-roots/apps:rw
probe -v /home/alex/docker:/mnt/stack-roots/apps:rw
docker compose -p photos up -d --no-build
test "$(facts)" = "$initial"

printf disposable >.guest-fixture
export CITADEL_TEST_HOST_DENIALS=1
# A separate system workload using even one authorized data directory
# blocks the project. Its stopped state must make no difference.
other=$(docker create --network none --label com.citadel.system-role=database --mount type=bind,src=/home/alex/docker/photos/data,dst=/var/store,readonly host-source:fixture /bin/busybox true)
export CITADEL_TEST_HOST_SYSTEM=1
probe -v /home/alex/docker:/mnt/stack-roots/apps:rw
unset CITADEL_TEST_HOST_SYSTEM
docker rm "$other" >/dev/null
probe -v /home/alex/docker:/mnt/stack-roots/apps:rw
unset CITADEL_TEST_HOST_DENIALS
test "$(facts)" = "$initial"
test "$(docker volume inspect photos_state)" = "$volume"
export CITADEL_TEST_HOST_ROLLOUT=1
probe -v /home/alex/docker:/mnt/stack-roots/apps:rw
grep -q 'REV: two' compose.yaml
test "$(docker exec photos-web-1 /bin/busybox env | grep "^REV=")" = REV=one
test "$(docker exec photos-web-1 /bin/busybox cat /data/marker)" = new
sed -i 's/REV: two/REV: one/' compose.yaml
initial="$(facts)"
docker compose -p photos up -d --no-build
test "$(facts)" = "$initial"
test "$(docker ps -aq | wc -l)" = 2
test "$(docker volume inspect photos_state)" = "$volume"
actual=$(docker inspect --format '{{range .Mounts}}{{.Source}} {{.Destination}} {{.RW}}{{println}}{{end}}' photos-web-1 | sed '/^$/d' | sort)
test "$actual" = "/home/alex/docker/photos/NOTICE /notice false
/home/alex/docker/photos/data /data true
/srv/citadel-data/apps/photos/archive /archive false"
test "$(docker compose -p photos ps --all -q | wc -l)" = 2

unset CITADEL_TEST_HOST_ROLLOUT
export CITADEL_TEST_HOST_BOUND=1
sed -i '/REV: one/a\      MESSAGE: ${BANNER:?required}\n      MODE: ${MODE:-prod}' compose.yaml
cp compose.yaml /run/prior.yaml
probe -v /home/alex/docker:/mnt/stack-roots/apps:rw
cmp compose.yaml /run/prior.yaml
test "$(docker exec photos-web-1 /bin/busybox env | grep '^MESSAGE=')" = MESSAGE=guest-only-bound
docker inspect photos-web-1 | jq -e '.[0].Config.Env | contains(["MODE=prod"]) and all(.[]; contains("citadel-check-")|not)' >/dev/null
test "$(docker ps -aq | wc -l)" = 2

# The running executor's private mounts still show the old tree. Change
# only the guest host namespace, never the executor or developer machine.
unset CITADEL_TEST_HOST_BOUND
sed -i '/MESSAGE:/d; /MODE:/d' compose.yaml
docker compose -p photos up -d --no-build
initial="$(facts)"
export CITADEL_TEST_HOST_DENIALS=1 CITADEL_TEST_HOST_BARRIERS=1
await_probe() {
    for _ in $(seq 1 400); do
        if [ -f "$1" ]; then return 0; fi
        sleep .1
    done
    echo "Missing mount probe barrier $1"
    exit 1
}
mkdir data/nested
probe -v /home/alex/docker:/mnt/stack-roots/apps:rw &
pending=$!
await_probe .ready-nested
mount -t tmpfs -o size=1m tmpfs data/nested
touch .changed-nested
await_probe .ready-restore
umount data/nested
touch .changed-restore
await_probe .ready-disk
umount /srv/citadel-data
test -d /srv/citadel-data/apps/photos/archive
test ! -e /srv/citadel-data/apps/photos/archive/marker
touch .changed-disk
wait "$pending"
test "$(facts)" = "$initial"
test "$(docker volume inspect photos_state)" = "$volume"
echo 'Live nested mount and detached backing store denied across private projections passed'
