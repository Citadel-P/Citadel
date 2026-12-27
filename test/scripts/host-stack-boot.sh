#!/bin/sh
# Runs only in the diskless Host acceptance guest. The caller supplies
# the reviewed binaries, system Compose plugin and PostgreSQL toolchain.
set -eu
set +x
test "$PPID" = 1
test -e /run/citadel-disposable-guest
test ! -e /dev/sda
test ! -e /dev/vda
test ! -e /dev/nvme0n1
test "$(ls /sys/class/net)" = lo
test -z "$(docker ps -aq)"
test -z "$(docker image ls -q)"
test -z "$(docker volume ls -q)"
umask 077
if test -f /browser-port; then
    # The runner exposes one ephemeral loopback listener. No default
    # route, DNS server or external network is installed.
    insmod /net.ko
    ip link set eth0 up
    ip addr add 10.0.2.15/24 dev eth0
    export CITADEL_STATIC_ROOT=/wwwroot
    port=$(cat /browser-port)
fi
executor=$(cat /executor)
case "$executor" in native | rootless | packaged | direct | edge) ;; *) exit 1 ;; esac
if [ "$executor" != packaged ] && ! test -f /agent.tar.gz; then mount -t tmpfs -o size=96M tmpfs /srv; fi
mkdir -p /run/pg /app/data /srv/compose/photos /srv/compose/.citadel-recovery
chmod 700 /run/pg /srv/compose/.citadel-recovery
chown postgres:postgres /run/pg
gosu postgres initdb --no-locale -E UTF8 -D /run/pg/main -A trust >/run/pg/initlog
gosu postgres pg_ctl -D /run/pg/main -o "-h '' -c jit=off -k /run/pg" -w -l /run/pg/pglog start || {
    tail -n 10 /run/pg/pglog
    exit 1
}
export PGHOST=/run/pg PGUSER=postgres PGDATABASE=postgres
psql -Atc "select version()"
createdb citadel_update_test_core
curl --version | head -1
jq -Mc --version
test ! -f /run/docker.pid || docker version --format '{{.Client.Version}} {{.Server.Version}}'
docker compose version --short
if [ "$executor" != rootless ]; then
    chmod 1777 /tmp
    chown -R 0:0 /usr/libexec
    chown 0:0 / /usr
    chmod go-w / /usr
    chmod -R go-w /usr/libexec
fi
export CITADEL_DATABASE_URL='postgresql://postgres@localhost/citadel_update_test_core?host=/run/pg' CITADEL_TRANSPORT_MODE=Disabled CITADEL_PUBLIC_URL=http://localhost:8000 CITADEL_HTTP_LISTEN_PORT=8000 CITADEL_DATA_ROOT=/app/data CITADEL_BOOTSTRAP_ADMIN_NAME=Guest CITADEL_BOOTSTRAP_ADMIN_EMAIL=admin@example.test CITADEL_BOOTSTRAP_ADMIN_PASSWORD_FILE=/run/pass
if test -f /browser-port; then
    cp /browser-password /run/pass
    export CITADEL_PUBLIC_URL="http://127.0.0.1:$port"
else
    head -c 32 /dev/urandom | base64 >/run/pass
fi
export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/srv/compose","executorPath":"/srv/compose","access":"readWrite"}]'
umask 022
mkdir -p /run/image/bin
cp /bin/busybox /run/image/bin/
ln -s busybox /run/image/bin/sh
tar cf - -C /run/image . | docker import - host-source:fixture
chown 0:0 /srv
chmod 755 /srv /srv/compose /srv/compose/photos
cat >/srv/compose/photos/compose.yaml <<'YAML'
services:
  web:
    image: host-source:fixture
    pull_policy: never
    command: ["/bin/busybox","sleep","900"]
    network_mode: none
    stop_grace_period: 1s
    environment:
      REV: one
  worker:
    image: host-source:fixture
    pull_policy: never
    command: ["/bin/busybox","sleep","900"]
    network_mode: none
    stop_grace_period: 1s
YAML
# Reserve actual application storage while keeping it outside source reads.
mkdir -p /srv/compose/photos/data
printf 'preserve' >/srv/compose/photos/data/marker
if test -f /browser-port; then
    sed -i '/^  web:/,/^  worker:/s|^    command: .*|    command: ["/bin/sh","-c","echo verified-guest-log-web \&\& exec /bin/busybox sleep 900"]|' /srv/compose/photos/compose.yaml
    sed -i '/^  worker:/,$s|^    command: .*|    command: ["/bin/sh","-c","echo verified-guest-log-worker \&\& trap exit TERM \&\& while :; do /bin/busybox sleep 1; done"]|' /srv/compose/photos/compose.yaml
else
    printf 'config-marker' >/srv/compose/photos/app.conf
    printf 'live-private-marker' >/srv/compose/photos/fixture.key
    {
        printf '# approved document\r\n'
        cat /srv/compose/photos/compose.yaml
    } >/run/initial-compose
    cat /run/initial-compose >/srv/compose/photos/compose.yaml
    sed -i '/^  web:/a\    volumes: ["./data:/data"]\n    configs: [app]\n    secrets: [token]' /srv/compose/photos/compose.yaml
    cat >>/srv/compose/photos/compose.yaml <<'YAML'
configs:
  app:
    file: ./app.conf
secrets:
  token:
    file: ./fixture.key
YAML
    sed -i '/^  worker:/a\    volumes: ["state:/state"]' /srv/compose/photos/compose.yaml
    printf 'volumes:\n  state: {}\n' >>/srv/compose/photos/compose.yaml
    mkdir -p /srv/citadel-data/apps
    chmod 755 /srv/citadel-data /srv/citadel-data/apps
    mkdir -p /srv/readonly/reports
    cat >/srv/readonly/reports/compose.yaml <<'YAML'
services:
  server:
    image: host-source:fixture
    pull_policy: never
    network_mode: none
    command: ["/bin/busybox","sleep","900"]
YAML
    chmod 755 /srv/readonly /srv/readonly/reports
    chmod 444 /srv/readonly/reports/compose.yaml
fi
with_storage() {
    if test -f /browser-port; then
        printf '%s' "$1"
        return
    fi
    echo "$1" | jq -Mc --arg prefix "$2" '.[0].dataSources=[{projectDirectory:"photos",path:"data",kind:"directory",access:"readWrite"},{projectDirectory:"photos",path:"app.conf",kind:"file",access:"read"},{projectDirectory:"photos",path:"fixture.key",kind:"file",access:"read"}]
        | .[0].dataSources+=[{projectDirectory:"bind_turnover",path:"data",kind:"directory",access:"readWrite"}]
        | .[0].dataSources+=[("photos_test","photos_next","root_first","root_last") as $p |
            ({path:"deploy/data",kind:"directory",access:"readWrite"},{path:"data",kind:"directory",access:"readWrite"},{path:"shared",kind:"directory",access:"readWrite"},{path:"file area/NOTICE",kind:"file",access:"read"},
            {path:"assets $one",kind:"directory",access:"read"},{path:"long",kind:"directory",access:"readWrite"},
            {path:("/srv/citadel-data/apps/"+$p+"/media"),kind:"directory",access:"read"})+{projectDirectory:$p}]
        | .+[{id:"reports",hostPath:"/srv/readonly",executorPath:($prefix+"/srv/readonly"),access:"read"}]'
}
CITADEL_STACK_HOST_ROOTS=$(with_storage "$CITADEL_STACK_HOST_ROOTS" '')
comparison_roots=$CITADEL_STACK_HOST_ROOTS
umask 077
base=http://127.0.0.1:8000/api/v1
if [ "$executor" = direct ] || [ "$executor" = edge ]; then
    base=https://127.0.0.1:8000/api/v1
    export OPENSSL_CONF=/dev/null
    mkdir -p /run/tls /app/agent /srv/decoy/photos
    printf '# core-decoy\n' >/srv/decoy/photos/compose.yaml
    printf '127.0.0.1 localhost\n' >/etc/hosts
    cd /run/tls
    if test -f /browser-port; then
        cp /ca.key /ca.pem .
    else
        openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -noenc -keyout ca.key -out ca.pem -days 2 -subj '/CN=Guest CA' -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign,cRLSign' >/dev/null
    fi
    printf 'basicConstraints=critical,CA:FALSE\nsubjectAltName=IP:127.0.0.1,DNS:localhost\nkeyUsage=digitalSignature\nextendedKeyUsage=serverAuth\n' >extensions
    for service in agent core; do
        openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -noenc -keyout "$service.key" -out "$service.csr" -subj '/CN=localhost' >/dev/null
        openssl x509 -req -in "$service.csr" -CA ca.pem -CAkey ca.key -CAcreateserial -out "$service.pem" -days 2 -extfile extensions
    done
    cd /
    export CURL_CA_BUNDLE=/run/tls/ca.pem CITADEL_CORE_AGENT_CA_CERTIFICATE_PATH=/run/tls/ca.pem CITADEL_EDGE_PUBLIC_GRPC_URL=https://127.0.0.1:8001 CITADEL_EDGE_GRPC_LISTEN_PORT=8001 CITADEL_TRANSPORT_MODE=Direct CITADEL_PUBLIC_URL=https://127.0.0.1:8000 CITADEL_INTERNAL_BASE_URL=https://127.0.0.1:8000 CITADEL_TLS_CERTIFICATE_PATH=/run/tls/core.pem CITADEL_TLS_PRIVATE_KEY_PATH=/run/tls/core.key
    roots=$CITADEL_STACK_HOST_ROOTS
    export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/srv/decoy","executorPath":"/srv/decoy","access":"read"}]'
    export CITADEL_HTTP_ALLOWED_HOSTS='127.0.0.1;localhost'
    if test -f /browser-port; then export CITADEL_PUBLIC_URL="https://127.0.0.1:$port"; fi
fi
if [ "$executor" = direct ]; then
    aid=$(cat /proc/sys/kernel/random/uuid)
    mkdir -m 700 /run/enroll
    citadel-agent direct-init-key /run/enroll/key >/dev/null
    echo "$aid=$(citadel-agent direct-public-key /run/enroll/key)" >/run/enroll/targets
    chmod 600 /run/enroll/targets
    export CITADEL_DIRECT_ENROLLMENTS_FILE=/run/enroll/targets
fi
if [ "$executor" = packaged ]; then
    export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/srv/compose","executorPath":"/mnt/stack-roots/apps","access":"readWrite"}]'
    CITADEL_STACK_HOST_ROOTS=$(with_storage "$CITADEL_STACK_HOST_ROOTS" /host)
    chown -R 65532:0 /app/data /srv/compose
    if test -f /core.tar.gz; then
        export CITADEL_STATIC_ROOT=/app/wwwroot
        docker load -i /core.tar.gz >/dev/null
        docker image inspect citadel-host-core:1 | jq -e '.[0].Config | .Entrypoint==["/sbin/tini","--","/usr/local/bin/citadel-entrypoint"] and .Labels["com.citadel.system-role"]=="core"' >/dev/null
        echo "Final image Core $(docker image inspect -f '{{.Id}}' citadel-host-core:1)"
    else
        umask 022
        mkdir -p /work/app /work/tmp /work/usr/bin
        chmod 1777 /work/tmp
        cp /usr/bin/citadel-server /work/app/
        if test -f /browser-port; then cp -a /wwwroot /work/; fi
        cp /usr/bin/docker /work/usr/bin/
        cp -a /usr/lib/x86_64-linux-gnu /work/usr/lib/
        chown -R 0:0 /work/usr
        chmod -R go-w /work/usr
        tar cf - -C /work . | docker import - citadel-host-core:1
    fi
    export CITADEL_DATABASE_URL='postgresql://postgres@localhost/citadel_update_test_core?host=/run/pg'
    chmod 711 /run/pg
    chown 65532:0 /run/pass
fi
launch_guest_core() {
    if [ "$executor" = packaged ]; then
        if test -f /core.tar.gz; then
            set -- citadel-host-core:1
        else
            set -- --user 65532:0 citadel-host-core:1 /app/citadel-server
        fi
        docker run --rm --name core --network host -v /:/host:ro -v /run/docker.sock:/var/run/docker.sock -v /app/data:/app/data -v /run/pg:/run/pg -v /run/pass:/run/pass:ro -v /srv/compose:/mnt/stack-roots/apps:rw -e CITADEL_STATIC_ROOT -e CITADEL_DATABASE_URL -e CITADEL_STACK_HOST_ROOTS -e CITADEL_TRANSPORT_MODE -e CITADEL_PUBLIC_URL -e CITADEL_HTTP_LISTEN_PORT -e CITADEL_DATA_ROOT -e CITADEL_BOOTSTRAP_ADMIN_NAME -e CITADEL_BOOTSTRAP_ADMIN_EMAIL -e CITADEL_BOOTSTRAP_ADMIN_PASSWORD_FILE "$@" >/run/core.log 2>&1 &
    else
        CITADEL_HOST_ROOT=/ citadel-server >/run/core.log 2>&1 &
    fi
    pid=$!
    for _ in $(seq 1 32); do
        curl -s -o /dev/null "$base/authentication/login" && break
        kill -0 "$pid" || break
        sleep .5
    done
    curl -s -o /dev/null -w "%{http_code}\n" "$base/" || {
        echo "Guest Core failed to start"
        exit 1
    }
    guest_core=$pid
}
launch_guest_core
export PGDATABASE=citadel_update_test_core
psql -Atc "select id, name, connectortype, status from platforms"
jq -Mc -n --rawfile p /run/pass '{emailOrName:"admin@example.test",password:($p|rtrimstr("\n"))}' | curl -s -H 'Content-Type: application/json' --data-binary @- "$base/authentication/login" >/run/login
jq -e '.nextStep=="Completed"' /run/login >/dev/null
token=$(jq -er .accessToken /run/login)
api() {
    local method route status
    method=$1
    route=$2
    shift 2
    status=$(curl -sS -H "Authorization: Bearer $token" -H 'Content-Type: application/json' "$base/$route" -X "$method" "$@" -o /run/body -w '%{http_code}')
    echo "$method $route $status"
    if [ "$status" -ge 300 ]; then
        echo "Setup request failed"
        exit 1
    fi
}
if [ "$executor" = packaged ] && test -f /core.tar.gz; then
    docker exec core sh -e -c 'grep -q "^Uid:[[:space:]]*65532" /proc/1/status || grep -q "^Uid:[[:space:]]*65532" /proc/[0-9]*/status'
fi
# In an image use the same enrolled keys, socket and host root projection
# as an installed Agent. Never pass an enrollment secret to the Docker CLI.
start_agent() {
    cd /
    if ! test -f /agent.tar.gz; then
        exec env -i HOME=/root PATH="$PATH" CITADEL_HOST_ROOT=/ CITADEL_STACK_HOST_ROOTS="$roots" "$@" citadel-agent
    fi
    if ! docker image inspect citadel-host-agent:1 >/dev/null 2>&1; then docker load -i /agent.tar.gz >/dev/null; fi
    docker image inspect citadel-host-agent:1 | jq -e '.[0].Config | .Entrypoint==["/sbin/tini","--","/app/citadel-agent"] and .Labels["com.citadel.system-role"]=="agent"' >/dev/null
    mkdir -p /run/enroll
    umask 077
    printf '%s\n' "$@" >/run/agent.env
    export CITADEL_STACK_HOST_ROOTS
    CITADEL_STACK_HOST_ROOTS=$(printf '%s' "$roots" | jq -Mc '.[0].executorPath="/mnt/stack-roots/apps" | if length>1 then .[1].executorPath="/host/srv/readonly" else . end')
    exec docker run --rm --name agent --network host --env-file /run/agent.env \
        -e CITADEL_STACK_HOST_ROOTS -v /:/host:ro -v /run/docker.sock:/var/run/docker.sock \
        -v /run/tls:/run/tls:ro -v /run/enroll:/run/enroll:ro -v /app/agent:/app/agent \
        -v /srv/compose:/mnt/stack-roots/apps:rw citadel-host-agent:1
}
launch_guest_agent() {
    case "$executor" in
        direct)
            start_agent CITADEL_DIRECT_IDENTITY_FILE=/run/enroll/key CITADEL_CORE_PUBLIC_KEY="$pub" CITADEL_AGENT_ID="$aid" CITADEL_AGENT_TLS_MODE=Direct CITADEL_AGENT_TLS_CERTIFICATE_PATH=/run/tls/agent.pem CITADEL_AGENT_TLS_PRIVATE_KEY_PATH=/run/tls/agent.key >/run/agent.log 2>&1 &
            ;;
        edge)
            start_agent CITADEL_AGENT_MODE=edge CITADEL_CORE_URL="$CITADEL_EDGE_PUBLIC_GRPC_URL" CITADEL_EDGE_ENROLLMENT_TOKEN="$enroll" CITADEL_EDGE_CORE_CA_CERTIFICATE_PATH=/run/tls/ca.pem CITADEL_EDGE_AGENT_KEY_PATH=/app/agent/key CITADEL_EDGE_IDENTITY_PATH=/app/agent/identity >/run/agent.log 2>&1 &
            ;;
        *) exit 1 ;;
    esac
    guest_agent=$!
}
stop_guest_agent() {
    if test -f /agent.tar.gz; then
        docker stop -t 10 agent >/dev/null
    else
        kill -TERM "$guest_agent"
    fi
    wait "$guest_agent" || true
    wait_for "select status <> 'Online' from platforms where id='$platform'" t
}
api GET platforms
case "$executor" in
    direct)
        api GET platforms/agent/setup
        pub=$(jq -er .hubPublicKey /run/body)
        launch_guest_agent
        if test -f /agent.tar.gz; then
            for _ in $(seq 1 60); do
                if test "$(docker inspect -f '{{.State.Running}}' agent 2>/dev/null)" = true; then break; fi
                sleep 1
            done
            echo "Final image Agent $(docker image inspect -f '{{.Id}}' citadel-host-agent:1)"
        fi
        sleep 1
        kill -0 "$guest_agent" || {
            echo "Guest Agent failed to start"
            exit 1
        }
        api POST platforms -d "{\"name\":\"DirectGuest\",\"connectorType\":\"Agent\",\"type\":\"Docker\",\"address\":\"https://127.0.0.1:9000\",\"agentId\":\"$aid\"}"
        platform=$(jq -er .id /run/body)
        test "$platform" = "$aid" || exit 1
        ;;
    edge)
        api POST platforms -d '{"name":"EdgeGuest","connectorType":"EdgeAgent","type":"Docker"}'
        platform=$(jq -er .id /run/body)
        api POST "platforms/$platform/edge/enrollments"
        enroll=$(jq -er .token /run/body)
        launch_guest_agent
        if test -f /agent.tar.gz; then
            for _ in $(seq 1 60); do
                if test "$(docker inspect -f '{{.State.Running}}' agent 2>/dev/null)" = true; then break; fi
                sleep 1
            done
            echo "Final image Agent $(docker image inspect -f '{{.Id}}' citadel-host-agent:1)"
        fi
        sleep 1
        kill -0 "$guest_agent" || {
            echo "Guest Agent failed to start"
            exit 1
        }
        ;;
    *)
        api POST platforms -d '{"name":"LocalGuest","connectorType":"Local","type":"Docker"}'
        platform=$(jq -er .id /run/body)
        ;;
esac
for _ in $(seq 1 60); do
    [ "$(psql -Atc 'select status from platforms')" = Online ] && break
    sleep .5
done
test "$(psql -Atc 'select status from platforms')" = Online
if test -f /browser-port; then
    # A separate browser context receives only Stack read, logs, inspect
    # and terminal permissions. Never grant this user Platform access.
    jq -cn --rawfile pw /browser-reader '{name:"Guest-reader",email:"reader@example.test",password:($pw|rtrimstr("\n"))}' >/run/new-reader
    api POST users --data-binary @/run/new-reader
    actor=$(jq -er .actorId /run/body)
    psql -v ON_ERROR_STOP=1 -v actor="$actor" >/dev/null <<'SQL'
CREATE FUNCTION guest_grant_stack() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
        VALUES(uuidv7(),TG_ARGV[0]::uuid,1,NEW.stackid,2,19);
    RETURN NULL;
END $$;
CREATE TRIGGER guest_access AFTER INSERT ON hoststacklinks FOR EACH ROW EXECUTE FUNCTION guest_grant_stack(:'actor');
SQL
    printf '#!/bin/sh\nexec nc 127.0.0.1 8000\n' >/run/local
    chmod +x /run/local
    echo 'Guest ready for browser'
    exec nc -ll -p 8020 -e /run/local
fi
. /host-stack-journey.sh
