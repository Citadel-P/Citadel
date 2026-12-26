#!/usr/bin/env bash
# A private, networkless Linux Docker daemon for the Local Host source test.
# Use a fresh PostgreSQL 19 database reached via a Unix socket outside /run.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
: "${CITADEL_WORKLOAD_DATABASE_URL:?Set the URL of a disposable PostgreSQL 19 database}"
test "$(id -u)" != 0 || { echo "Run the fixture as an unprivileged user." >&2; exit 1; }
fixture="$(SQLX_OFFLINE=true cargo test --locked -p citadel-adapters --test host_stack_local --no-run --message-format=json |
  python3 -c 'import json,sys
entries = (json.loads(line) for line in sys.stdin)
print([e["executable"] for e in entries if e.get("target", {}).get("name") == "host_stack_local" and e.get("executable")][0])' )"
test -x "$fixture"
unshare --user --map-root-user --mount --pid --fork --mount-proc --net --uts --ipc bash -s -- "$fixture" <<'ISOLATED'
set -euo pipefail
umask 077
mount --make-rprivate /
mount -t tmpfs -o size=128m tmpfs /run
mount -t tmpfs -o size=8m tmpfs /srv
export HOME=/run/home XDG_RUNTIME_DIR=/run/runtime XDG_CONFIG_HOME=/run/config DOCKER_CONFIG=/run/home/.docker
mkdir -p "$HOME" "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$DOCKER_CONFIG" /srv/compose/photos/deploy /srv/compose/notes
unset DOCKER_CONTEXT DOCKER_TLS_VERIFY DOCKER_CERT_PATH DOCKER_API_VERSION
export DOCKER_HOST=unix:///run/citadel-isolated.sock
export CITADEL_STACK_HOST_ROOTS='[{"id":"apps","hostPath":"/srv/compose","executorPath":"/srv/compose","access":"read","dataSources":[
  {"projectDirectory":"photos","path":"deploy/data","kind":"directory","access":"readWrite"},
  {"projectDirectory":"photos","path":"deploy/missing","kind":"directory","access":"readWrite"},
  {"projectDirectory":"photos","path":"deploy/linked","kind":"directory","access":"readWrite"},
  {"projectDirectory":"photos","path":"deploy/mounted","kind":"directory","access":"readWrite"},
  {"projectDirectory":"photos","path":"deploy/wrong","kind":"file","access":"read"},
  {"projectDirectory":"photos","path":"shared","kind":"directory","access":"readWrite"},
  {"projectDirectory":"photos","path":"deploy/config","kind":"file","access":"read"},
  {"projectDirectory":"photos","path":"deploy/assets $one","kind":"directory","access":"read"}
]}]'
mkdir -p /srv/compose/photos/{deploy/data,shared,overrides} '/srv/compose/photos/deploy/assets $one'
mkdir -p /srv/compose/photos/deploy/{wrong,mounted/nested}
mount -t tmpfs -o size=1m tmpfs /srv/compose/photos/deploy/mounted/nested
ln -s data /srv/compose/photos/deploy/linked
for case_name in missing linked mounted wrong; do
  printf 'services: {web: {image: test, volumes: ["./%s:/app:ro"]}}\n' "$case_name" >"/srv/compose/photos/deploy/$case_name.yaml"
done
printf 'private-marker\n' > /srv/compose/photos/deploy/config
cat >/srv/compose/photos/deploy/compose.yaml <<'YAML'
services:
  web:
    image: test
    env_file: ../app.env
    volumes:
      - ./data:/data
      - ../shared:/shared:rw
      - ./config:/config:ro
      - state:/state
      - /anon
      - type: bind
        source: ./config
        target: /long
        read_only: true
        bind:
          create_host_path: false
volumes: {state: {}}
YAML
cat >/srv/compose/photos/overrides/prod.yaml <<'YAML'
services:
  web:
    volumes:
      - ./assets $$one:/assets:ro
      - ../shared:/data:rw
YAML
printf 'KEY=canary\n' > /srv/compose/photos/app.env
printf 'services:\n  notes:\n    image: test\n' > /srv/compose/notes/compose.yaml
printf '{}\n' > /run/daemon.json
dockerd --group=0 --config-file=/run/daemon.json --host="$DOCKER_HOST" --exec-root=/run/dockerd \
  --data-root=/run/testdata --pidfile=/run/host-test.pid --storage-driver=vfs --bridge=none \
  --iptables=false --ip6tables=false --ip-forward=false --ip-masq=false > /run/docker.log 2>&1 &
daemon=$!
trap 'kill -TERM "$daemon" 2>/dev/null || true; wait "$daemon" || true' EXIT
for _ in $(seq 1 80); do
  if ! kill -0 "$daemon" 2>/dev/null; then tail -7 /run/docker.log; exit 1; fi
  if docker --host="$DOCKER_HOST" info >/dev/null 2>&1; then break; fi
  sleep .25
done
docker --host="$DOCKER_HOST" version --format 'Docker CLI {{.Client.Version}} / Engine {{.Server.Version}}'
CITADEL_HOST_TEST_DAEMON="$(docker --host="$DOCKER_HOST" info --format '{{.ID}}')"
export CITADEL_HOST_TEST_DAEMON
docker --host="$DOCKER_HOST" volume create --label com.docker.compose.project=occupied test_leftover >/dev/null
# Configuration-only C8 controls. Keep the output and hashes private.
/usr/libexec/docker/cli-plugins/docker-compose version --short
python3 - <<'PYTHON'
from pathlib import Path
import tempfile, json, subprocess
with tempfile.TemporaryDirectory(dir="/run") as folder:
    root = Path(folder)
    (root / "data").mkdir()
    plugin = "/usr/libexec/docker/cli-plugins/docker-compose"
    env={"PATH":"/usr/bin:/bin", "DOCKER_HOST":"unix://"+folder+"/absent.sock","HOME":folder,"DOCKER_CONFIG":folder,"COMPOSE_DISABLE_ENV_FILE":"1"}
    def inspect_config(mount):
        spec = {"services":{"web":{"image":"test","volumes":[mount]}}}
        cmd=[plugin,"-p","photos","-f","-","config"]
        def run(*args):
            return subprocess.run(cmd+list(args),cwd=folder,env=env,input=json.dumps(spec),capture_output=True,timeout=5,text=True,check=True).stdout
        return json.loads(run("--format","json")),run("--hash","*")
    for mode in ["",":ro",":rw"]:
        short=inspect_config("./data:/data"+mode)
        long={"type":"bind","source":"./data","target":"/data","read_only":mode==":ro"}
        for flag in [True,False,None,{}]:
            model,digest=inspect_config(long if flag is None else dict(long,bind=flag if flag=={} else {"create_host_path":flag}))
            expected = flag is True or flag == {}
            if (model == short[0]) != expected or (digest == short[1]) != expected:
                raise SystemExit("Compose model or service hash semantics changed")
    print("C8 configuration and service hash controls passed")
PYTHON
"$1" --ignored --test-threads=1
test ! -e /srv/compose/photos/deploy/missing
test "$(cat /srv/compose/photos/deploy/config)" = private-marker
test "$(docker --host="$DOCKER_HOST" info --format '{{.Containers}}')" = 0
ISOLATED
