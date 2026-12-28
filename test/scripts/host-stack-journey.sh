#!/bin/sh
# Invoked by the guest init after setting up local PostgreSQL and the executor.
# Never connect to a caller's context, host socket, database or API.
set -eu
set +x
test "$PPID" = 1
test -e /run/citadel-disposable-guest
test ! -e /dev/sda
test ! -e /dev/vda
test ! -e /dev/nvme0n1
test "$(ls /sys/class/net)" = lo
test "$PGHOST" = /run/pg
test "$PGDATABASE" = citadel_update_test_core
test "$(psql -Atc 'select count(*) from stacks')" = 0
test "$(psql -Atc 'select count(*) from platforms')" = 1
unset DOCKER_CONTEXT DOCKER_TLS_VERIFY DOCKER_CERT_PATH
export DOCKER_HOST=unix:///run/docker.sock
test "$(docker version --format '{{.Client.Version}}')" = 29.9.2
test "$(docker compose version --short)" = 5.6.1
case "$base" in
    https://127.0.0.1:8000/api/v1 | http://127.0.0.1:8000/api/v1) ;;
    *) exit 1 ;;
esac
test -z "$(docker ps -aq --filter label=com.docker.compose.project=family_photos)"
uuid() { cat /proc/sys/kernel/random/uuid; }
db() { psql -v ON_ERROR_STOP=1 -Atc "$1"; }
request() {
    local expected method path code
    expected=$1
    method=$2
    path=$3
    shift 3
    code=$(curl -sS --max-time 120 -X "$method" -H "Authorization: Bearer $token" \
        -H 'Content-Type: application/json' "$base/$path" "$@" -o /run/body -w '%{http_code}')
    if [ "$code" != "$expected" ]; then
        echo "Unexpected status $code on $method $path, expected $expected"
        exit 1
    fi
}
post() { request 200 POST "$1" -d "$2"; }
cli() { (cd /srv/compose/photos && docker compose --progress quiet -p family_photos -f compose.yaml "$@"); }
web() { docker inspect -f '{{.Id}}' family_photos-web-1; }
worker() { docker inspect -f '{{.Id}} {{.State.StartedAt}}' family_photos-worker-1; }
revision() { docker exec family_photos-web-1 /bin/busybox env | sed -n 's/^REV=//p'; }
proof() {
    docker inspect --format '{{.Id}} {{.State.StartedAt}} {{.State.Status}}' family_photos-web-1 family_photos-worker-1
    docker volume inspect --format '{{.CreatedAt}} {{.Mountpoint}}' family_photos_state
    docker inspect family_photos-web-1 family_photos-worker-1 | jq -MceS 'map([(.Mounts | sort_by(.Destination)),.NetworkSettings.Networks])'
    sha256sum /srv/compose/photos/compose.yaml /srv/compose/photos/app.conf /srv/compose/photos/fixture.key
}
wait_inventory() {
    for _ in $(seq 1 60); do
        if [ "$(db "select count(*) from containers where stack='family_photos' and dockercontainerid in ('$(web)','${stable%% *}')")" = 2 ] &&
            [ "$(db "select count(*) from containers where stack='family_photos'")" = 2 ]; then return; fi
        sleep .5
    done
    echo "Missing or stale inventory"
    exit 1
}
wait_for() {
    local statement expected value
    statement=$1
    expected=$2
    for _ in $(seq 1 90); do
        value=$(db "$statement")
        [ "$value" = "$expected" ] && return
        sleep .5
    done
    echo "Guest observation did not converge"
    db 'select grantrevision, continuitylost,lastempty is null,requiresreview, extract(epoch from nextsourcecheck-now()) from hoststacklinks'
    db 'select sourcestate, scansequence, sourcesequence, membershiprevision from hoststacklinks'
    db 'select proof, suspended, retiredat is null from hoststackmembers'
    db 'select reason from hoststackholds'
    exit 1
}
consent() {
    local action url review
    action=$1
    echo "Guest reviewing $action"
    if [ "$action" = Admit ]; then
        wait_for "select count(*) from hoststackholds where reason='Candidate' and containerid='$(web)'" 1
    fi
    url=$src/ownership
    if [ "$action" = Deployment ]; then url=$src/deployment-authorization; fi
    request 200 PUT "$url" -d "{\"action\":\"$action\",\"acknowledge\":false}"
    review=$(jq -er .reviewId /run/body)
    request 200 PUT "$url" -d "{\"action\":\"$action\",\"acknowledge\":true,\"reviewId\":\"$review\"}"
}
deployment_review() {
    local payload
    payload=$(jq -cn --arg op "$2" --arg r "${3:-}" '{"$type":"Deployment",operationId:$op,rollbackReleaseId:(if $r=="" then null else $r end)}')
    request "$1" POST "$src/review" -d "$payload"
    if [ "$1" = 200 ]; then
        jq -e --arg op "$2" '."$type"=="Deployment" and .operationId==$op and .reviewId!=null' /run/body >/dev/null
    fi
}
off() {
    deployment_review 409 "$(uuid)"
    test "$(db 'select count(*) from hoststackattempts')" = 0
}
deploy() {
    local op rollback review path body releases
    op=$(uuid)
    rollback=${1:-}
    deployment_review 200 "$op" "$rollback"
    review=$(jq -er .reviewId /run/body)
    path=stacks/apply
    if [ -n "$rollback" ]; then path=stacks/rollback; fi
    body=$(jq -cn --arg s "$stack" --arg h "$review" --arg op "$op" --arg r "$rollback" \
        '{host:{operationId:$op,reviewId:$h,acknowledge:true}}+(if $r=="" then {id:$s} else {stackId:$s,releaseId:$r} end)')
    releases=$(db 'select count(*) from hoststacksnapshots')
    request 403 POST "$path" -d "$(echo "$body" | jq -c '.host.acknowledge=false')"
    post "$path" "$body"
    if ! jq -e '.[-1].hostDecision=="Confirmed"' /run/body >/dev/null; then
        echo 'Guest expected a confirmed deployment'
        db "select purpose,decision,commandoutcome,verification from hoststackattempts where operationkey='$op'"
        exit 1
    fi
    post "$path" "$body"
    jq -e '.[-1].hostDecision=="Confirmed"' /run/body >/dev/null
    test "$(db 'select count(*) from hoststacksnapshots')" = "$((releases + 1))"
    test "$(db "select count(*) from hoststackattempts where operationkey='$op' and decision='Confirmed' and commandoutcome='Succeeded' and verification='Verified'")" = 1
}
detach() {
    local version
    proof >/run/before
    request 200 GET "stacks/$stack"
    version=$(jq -er .rowVersion /run/body)
    request 204 POST "stacks/$stack/unmanage" -d "{\"rowVersion\":$version,\"projectName\":\"family_photos\"}"
    test "$(db 'select count(*) from hoststacklinks')" = 0
    test "$(db 'select count(*) from hoststackmembers')" = 0
    proof >/run/after
    cmp /run/before /run/after
}
operator_session() {
    local mail mode
    mode=$1
    mail="guest-$mode@example.test"
    openssl rand -hex 30 >/run/operator-pass
    jq -cn --arg mail "$mail" --arg name "Guest-$mode" --rawfile pw /run/operator-pass \
        '{name:$name,email:$mail,password:($pw|rtrimstr("\n"))}' >/run/new-user
    request 200 POST users --data-binary @/run/new-user
    # Model retained, scoped permissions on a populated database. Community
    # enforces existing assignments. Do not change any product entitlements.
    local platform_bits stack_bits platform_level stack_level
    platform_level=1
    stack_level=4
    actor=$(jq -er .actorId /run/body)
    platform_bits=32768
    stack_bits=131076
    case "$mode" in
        stack-only)
            stack_level=1
            stack_bits=19
            ;;
        without-apply) stack_bits=131072 ;;
        without-deploy) stack_bits=4 ;;
        without-source) platform_bits=0 ;;
        viewer)
            platform_bits=0
            stack_bits=0
            stack_level=1
            ;;
        maintainer)
            stack_bits=0
            stack_level=2
            ;;
        approver)
            platform_bits=98304
            platform_level=2
            stack_bits=0
            stack_level=2
            ;;
        editor)
            platform_bits=98304
            platform_level=2
            stack_bits=16416
            stack_level=2
            ;;
        binds) ;;
        *) exit 1 ;;
    esac
    if [ "$mode" = stack-only ]; then
        db "insert into resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
            values(uuidv7(),'$actor',$stack_level,'$stack',2,$stack_bits)" >/dev/null
    else
        db "insert into resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
            values(uuidv7(),'$actor',$platform_level,'$platform',0,$platform_bits),(uuidv7(),'$actor',$stack_level,'$stack',2,$stack_bits)" >/dev/null
    fi
    jq -cn --arg mail "$mail" --rawfile pw /run/operator-pass '{emailOrName:$mail,password:($pw|rtrimstr("\n"))}' |
        curl -sf -H 'Content-Type: application/json' --data-binary @- "$base/authentication/login" >/run/operator
    token=$(jq -er .accessToken /run/operator)
}
selection='{"$type":"Host","projectName":"family_photos","rootId":"apps","projectDirectory":"photos","composePaths":["compose.yaml"],"workingDirectory":".","envMode":"Default"}'
projects=platforms/$platform/host-stack-projects
request 200 GET "platforms/$platform/host-stack-roots"
jq -e 'any(.roots[]; .id=="apps" and .canLink and .canEdit and .canDeploy and .canImport)' /run/body >/dev/null
# Exercise the running Core or Agent with its existing installer mapping.
directory_api=platforms/$platform/host-stack-roots
mkdir -p /srv/library/photos
printf 'name: scoped_photos\nservices:\n  web:\n    image: citadel-host-test:1\n    env_file: [web.env]\n' >/srv/library/photos/compose.yaml
printf 'WEB=scoped-private-canary\n' >/srv/library/photos/web.env
chmod 755 /srv/library /srv/library/photos
chmod 644 /srv/library/photos/compose.yaml /srv/library/photos/web.env
# A private project must never add its parent to discovery.
post "platforms/$platform/host-stack-file" '{"path":"/srv/library/photos/compose.yaml"}'
jq -e '.selection.projectName=="scoped_photos" and .services==["web"] and any(.files[]; .path=="web.env" and .present)' /run/body >/dev/null
if grep -Eq 'scoped-private-canary|/srv/library' /run/body; then exit 1; fi
scoped=$(jq -ce '.selection + {"$type":"Host"}' /run/body)
post "$projects" "$(jq -cn --argjson s "$scoped" '{rootId:$s.rootId,selection:$s}')"
proof=$(jq -er .linkReviewId /run/body)
post stacks "$(jq -cn --argjson s "$scoped" --arg l "$proof" --arg p "$platform" '{name:"scoped_photos",stackSource:"Host",spec:$s,hostReviewId:$l,platformId:$p}')"
scoped_id=$(jq -er .id /run/body)
scoped_version=$(jq -er .rowVersion /run/body)
request 200 GET "$directory_api"
jq -e '.canLoadFile and (.roots | map(.id))==["apps"]' /run/body >/dev/null
post "stacks/$scoped_id/host-source/review" '{"$type":"Comparison"}'
jq -e '."$type"=="Comparison" and .selection.projectName=="scoped_photos"' /run/body >/dev/null
request 204 POST "stacks/$scoped_id/unmanage" -d "$(jq -cn --argjson version "$scoped_version" '{rowVersion:$version,projectName:"scoped_photos"}')"
test -s /srv/library/photos/web.env
test -s /srv/library/photos/compose.yaml

post "$projects" '{"rootId":"apps"}'
post "$projects" "$(jq -cn --argjson s "$selection" '{rootId:"apps",selection:$s}')"
link=$(jq -er .linkReviewId /run/body)
post stacks "$(jq -cn --argjson s "$selection" --arg l "$link" --arg p "$platform" '{name:"family_photos",stackSource:"Host",spec:$s,hostReviewId:$l,platformId:$p}')"
stack=$(jq -er .id /run/body)
src=stacks/$stack/host-source
off
# A generic caller cannot reach managed claim, restore, deletion or control
# using a Host ID. Exercise both orders with a real managed Stack.
generic_requests() (
    set -eu
    post stacks "$(jq -cn --arg p "$platform" '{name:"mixed-control",platformId:$p,stackSource:"WebEditor",spec:{"$type":"WebEditor",composeFile:"services:\n  idle:\n    image: citadel-host-test:1\n    pull_policy: never\n",updateBehavior:"Disabled",destroyBeforeDeploy:false}}')"
    managed=$(jq -er .id /run/body)
    request 200 GET "stacks/$stack"
    version=$(jq -er .rowVersion /run/body)
    descriptor=$(db "select currentstackreleaseid from stacks where id='$stack'")
    request 400 PATCH "stacks/$stack" -d "$(jq -cn --argjson v "$version" '{name:"different",rowVersion:$v}')"
    request 400 POST stacks/apply -d "{\"id\":\"$stack\"}"
    request 400 POST stacks/apply -d "{\"id\":\"$stack\",\"recreate\":true}"
    request 400 POST stacks/rollback -d "{\"stackId\":\"$stack\",\"releaseId\":\"$descriptor\"}"
    request 400 POST stacks/apply -d "{\"id\":\"$stack\",\"id\":\"$managed\"}"
    request 400 POST "$src/review" -d '{}'
    request 400 POST "$src/review" -d '{"$type":"Comparison","decision":"Confirmed"}'
    request 400 POST "$src/review" -d '{"$type":"History","$type":"Comparison"}'
    request 400 POST "$src/review" -d '{"$type":"Deployment"}'
    for ids in "[\"$managed\",\"$stack\"]" "[\"$stack\",\"$managed\"]"; do
        request 400 POST stacks/start -d "$ids"
        request 400 DELETE stacks -d "$ids"
    done
    test "$(db "select count(*) from stacks where id in ('$managed','$stack') and controlstate='Idle'")" = 2
    test "$(db "select currentstackreleaseid from stacks where id='$stack' and name='family_photos' and rowversion=$version")" = "$descriptor"
    test "$(db 'select count(*) from hoststackattempts')" = 0
    test "$(db 'select count(*) from hoststackdecisions')" = 0
    test -z "$(docker ps --all -q --filter label=com.docker.compose.project=family_photos)"
    echo 'Generic Apply, rollback, PATCH, mixed control and deletion denied before dispatch passed'
)
generic_requests
consent Deployment
(
    operator_session binds
    printf '%s' "$actor" >/run/deployer-id
    cp /run/operator /run/deployer
    deployment_review 409 "$(uuid)"
    test -z "$(docker ps --all -q --filter label=com.docker.compose.project=family_photos)"
)
echo "Non-administrator bind deployment blocked"
deploy
release=$(db 'select confirmedreleaseid from hoststacklinks')
test -n "$release"
first=$(web)
stable=$(worker)
test "$(docker exec family_photos-web-1 /bin/busybox cat /data/marker)" = preserve
docker exec family_photos-web-1 /bin/busybox sh -c 'echo edited >/data/marker'
test "$(cat /srv/compose/photos/data/marker)" = edited
test "$(docker exec family_photos-web-1 /bin/busybox cat /app)" = config-marker
test "$(docker exec family_photos-web-1 /bin/busybox cat /run/secrets/token)" = live-private-marker
docker inspect "$first" | jq -e '.[0].Mounts | any(.[]; .Destination=="/app" and .Source=="/srv/compose/photos/app.conf" and (.RW|not)) and any(.[]; .Destination=="/run/secrets/token" and .Source=="/srv/compose/photos/fixture.key" and (.RW|not))' >/dev/null
if grep -q 'live-private-marker' /run/body; then exit 1; fi
echo 'Live read-only config and secret verified'
docker exec family_photos-worker-1 /bin/busybox sh -c 'echo durable >/state/marker'
storage=$(docker volume inspect family_photos_state --format '{{.CreatedAt}} {{.Mountpoint}}')
wait_inventory
test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 0
(
    operator_session viewer
    request 200 GET "stacks/$stack"
    request 403 POST "$src/review" -d '{"$type":"Comparison"}'
    request 403 GET "$src/approvals"
    request 403 PUT "$src/ownership" -d '{"action":"Admit","acknowledge":false}'
)
(
    operator_session maintainer
    post "$src/review" '{"$type":"Comparison"}'
    document=$(jq -er '.fileIds[0]' /run/body)
    request 403 POST "$src/file" -d "$(jq -cn --arg id "$document" '{fileId:$id}')"
    request 403 PUT "$src/ownership" -d '{"action":"Admit","acknowledge":false}'
)
(
    operator_session approver
    request 403 PUT "$src/ownership" -d '{"action":"Automatic","acknowledge":false}'
    request 403 PUT "$src/deployment-authorization" -d '{"action":"Deployment","acknowledge":false}'
    consent Admit
)
test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 2
echo 'Host first deployment and Strict admission passed'
deploy
test "$(web)" = "$first"
test "$(worker)" = "$stable"
echo 'Verified no-op and duplicate operation passed'
if [ "$executor" = rootless ]; then
    echo 'HOST_JOURNEY_PASSED rootless'
    exit 0
fi
member_action() {
    request 204 POST "stacks/$1" -d "[\"$stack\"]"
    test "$(web)" = "$first"
    test "$(worker | cut -d' ' -f1)" = "${stable%% *}"
    for id in "$first" "${stable%% *}"; do
        test "$(docker inspect -f '{{.State.Status}}' "$id")" = "$2"
    done
}
echo 'Testing exact member state actions'
member_action pause paused
member_action resume running
member_action stop exited
member_action start running
member_action restart running
test "$(worker)" != "$stable"
stable=$(worker)
test "$(db "select count(*) from hoststackattempts where purpose='State' and commandoutcome='Succeeded'")" = 5
echo 'Exact-ID pause, resume, stop, start and restart passed'

post "$src/review" '{"$type":"Comparison"}'
file=$(jq -er '.fileIds[0]' /run/body)
post "$src/file" "{\"fileId\":\"$file\"}"
jq -e '.writable and (.contents|contains("REV: one"))' /run/body >/dev/null
cp /run/body /run/admin-edit
(
    operator_session editor
    input=$(jq -cn --arg id "$file" '{fileId:$id}')
    post "$src/file" "$input"
    jq -e '.writable and .original==null and (.contents|contains("REV: one"))' /run/body >/dev/null
    request 403 POST "$src/review" -d '{"$type":"History"}'
    # A cached positive check cannot disclose the file after grant removal.
    db "delete from resourceaccesses where actorid='$actor' and resourceid='$platform'" >/dev/null
    request 403 POST "$src/file" -d "$input"
    if grep -Fq 'REV: one' /run/body; then exit 1; fi
)
cp /run/admin-edit /run/body
echo 'Viewer, maintainer, approver, editor and read revocation passed'
# Keep an external writer open on the original inode across the exchange.
original_metadata=$(stat -c '%u:%g:%a' /srv/compose/photos/compose.yaml)
exec 9>>/srv/compose/photos/compose.yaml
save=$(uuid)
jq -c --arg file "$file" --arg op "$save" '{fileId:$file, operationId:$op,guard,rowVersion,contents:(.contents|sub("REV: one";"REV: two"))}' /run/body >/run/draft
request 200 PUT "$src/file" --data-binary @/run/draft
review=$(jq -er .reviewId /run/body)
jq -c --arg review "$review" '.+{reviewId:$review}' /run/draft >/run/confirmed
request 200 PUT "$src/file" --data-binary @/run/confirmed
jq -e '.status=="Saved"' /run/body >/dev/null
saved_inode=$(stat -c '%d:%i' /srv/compose/photos/compose.yaml)
request 200 GET "$src/saves/$save"
jq -e '.status=="Saved"' /run/body >/dev/null
# Lost reply, same key, then a different write under that key.
request 200 PUT "$src/file" --data-binary @/run/confirmed
jq -e '.status=="Saved"' /run/body >/dev/null
request 409 PUT "$src/file" -d "$(jq -Mc '.contents+=" # conflicting retry"' /run/confirmed)"
test "$saved_inode" = "$(stat -c '%d:%i' /srv/compose/photos/compose.yaml)"
test "$original_metadata" = "$(stat -c '%u:%g:%a' /srv/compose/photos/compose.yaml)"
jq -j .contents /run/confirmed >/run/saved-document
cmp /run/saved-document /srv/compose/photos/compose.yaml
printf '# approved document\r\n' >/run/expected-header
head -n1 /srv/compose/photos/compose.yaml >/run/actual-header
cmp /run/expected-header /run/actual-header
test "$(revision)" = one
cp /srv/compose/photos/compose.yaml /run/revision-b
grep -q 'REV: two' /run/revision-b
echo 'Reviewed save, status lookup and unchanged runtime passed'
deploy
test "$(web)" != "$first"
test "$(worker)" = "$stable"
test "$(revision)" = two
wait_inventory
consent Admit
deploy "$release"
test "$(worker)" = "$stable"
test "$(revision)" = one
cmp /run/revision-b /srv/compose/photos/compose.yaml
test "$(docker exec family_photos-web-1 /bin/busybox cat /data/marker)" = edited
test "$(docker exec family_photos-worker-1 /bin/busybox cat /state/marker)" = durable
test "$(docker volume inspect family_photos_state --format '{{.CreatedAt}} {{.Mountpoint}}')" = "$storage"
post "$src/review" '{"$type":"Comparison"}'
jq -e '.changedFiles|index("compose.yaml")!=null' /run/body >/dev/null
echo 'Web replacement and rollback with pending disk revision passed'
wait_inventory
consent Admit
deploy
test "$(worker)" = "$stable"
test "$(revision)" = two
wait_inventory
echo '# late editor' >&9
exec 9>&-
before=$(db 'select count(*) from hoststackattempts')
deployment_review 409 "$(uuid)"
test "$(db 'select count(*) from hoststackattempts')" = "$before"
request 200 GET "$src/saves/$save"
jq -e '.status=="Conflict"' /run/body >/dev/null
request 200 GET "stacks/$stack"
request 409 POST "stacks/$stack/unmanage" -d "$(jq -Mc '{rowVersion,projectName:"family_photos"}' /run/body)"
post "$src/review" '{"$type":"Documents"}'
jq -e --arg save "$save" '."$type"=="Documents" and .pendingSave==$save' /run/body >/dev/null
wait_for "select permitexpiresat<now() from hoststackattempts where operationkey='$save'" t
post "$src/saves/$save/resolve" '{}'
resolution=$(jq -er .reviewId /run/body)
post "$src/saves/$save/resolve" "{\"reviewId\":\"$resolution\"}"
jq -e '.status=="Resolved"' /run/body >/dev/null
grep -q 'late editor' /srv/compose/.citadel-recovery/*/exchange
cmp /run/revision-b /srv/compose/photos/compose.yaml
echo 'Late writer fenced and both versions preserved after audited resolution passed'
consent Admit
mv /srv/compose/photos/compose.yaml /srv/compose/photos/held
db 'update hoststacklinks set nextsourcecheck=now()' >/dev/null
wait_for 'select sourcestate from hoststacklinks' Missing
deploy "$release"
test "$(revision)" = one
test "$(worker)" = "$stable"
test ! -e /srv/compose/photos/compose.yaml
wait_inventory
wait_for "select count(*) from hoststackholds where reason='Candidate' and containerid='$(web)'" 1
snapshot=$(db 'select confirmedreleaseid from hoststacklinks')
test "$snapshot" != "$release"
request 409 PUT "$src/ownership" -d "{\"action\":\"Admit\",\"releaseId\":\"$release\",\"acknowledge\":false}"
request 200 PUT "$src/ownership" -d "{\"action\":\"Admit\",\"releaseId\":\"$snapshot\",\"acknowledge\":false}"
approval=$(jq -er .reviewId /run/body)
request 200 PUT "$src/ownership" -d "{\"action\":\"Admit\",\"releaseId\":\"$snapshot\",\"reviewId\":\"$approval\",\"acknowledge\":true}"
test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 2
# Simulate a broken external edit in the same approved, writable object.
mv /srv/compose/photos/held /srv/compose/photos/compose.yaml
printf 'services: [invalid\n' >/srv/compose/photos/compose.yaml
db 'update hoststacklinks set nextsourcecheck=now()' >/dev/null
wait_for 'select sourcestate from hoststacklinks' Invalid
sha256sum /srv/compose/photos/compose.yaml >/run/bad-yaml
deploy "$release"
test "$(revision)" = one
test "$(worker)" = "$stable"
sha256sum -c /run/bad-yaml
# Repair is a reviewed Save, never an implicit side effect of rollback.
db 'update hoststacklinks set nextsourcecheck=now()' >/dev/null
wait_for 'select sourcestate from hoststacklinks' Invalid
repair_release=$(db 'select confirmedreleaseid from hoststacklinks')
repair_id=$(uuid)
post "$src/file" "{\"fileId\":\"$file\"}"
jq -e '.writable and .contents=="services: [invalid\n"' /run/body >/dev/null
jq -c --arg file "$file" --arg op "$repair_id" --rawfile contents /run/revision-b \
    '{fileId:$file,operationId:$op,guard,rowVersion,contents:$contents}' /run/body >/run/repair
request 200 PUT "$src/file" --data-binary @/run/repair
repair_review=$(jq -er .reviewId /run/body)
request 200 PUT "$src/file" -d "$(jq -c --arg id "$repair_review" '.+{reviewId:$id}' /run/repair)"
jq -e '.status=="Saved"' /run/body >/dev/null
test "$(db 'select confirmedreleaseid from hoststacklinks')" = "$repair_release"
test "$(worker)" = "$stable"
test "$(revision)" = one
cmp /run/revision-b /srv/compose/photos/compose.yaml
test "$original_metadata" = "$(stat -c '%u:%g:%a' /srv/compose/photos/compose.yaml)"
echo 'Conditional repair of an invalid selected document passed'
echo 'Rollback with missing and invalid YAML and historical access review passed'
# A changed file behind an installed read-only bind invalidates the slot.
# A surviving worker must keep its own authority. No Engine command may run.
proof >/run/pre-veto
prior_release=$(db 'select confirmedreleaseid from hoststacklinks')
before=$(db 'select count(*) from hoststackattempts where permitusedat is not null')
printf changed >/srv/compose/photos/fixture.key
deployment_review 409 "$(uuid)" "$release"
deployment_review 409 "$(uuid)"
request 409 POST stacks/restart -d "[\"$stack\"]"
db 'update hoststacklinks set nextsourcecheck=now()' >/dev/null
wait_for "select count(*) from hoststackholds where service='web' and reason='Storage'" 1
# A scan can win the race with a state request. Do not silently downgrade
# the requested project action to just the unaffected worker.
request 409 POST stacks/start -d "[\"$stack\"]"
request 409 POST stacks/restart -d "[\"$stack\"]"
test "$(db "select dockercontainerid from containers where verified_stack_owner(containers)='$stack'")" = "${stable%% *}"
printf live-private-marker >/srv/compose/photos/fixture.key
seq_before=$(db 'select sourcesequence from hoststacklinks')
db 'update hoststacklinks set nextsourcecheck=now()' >/dev/null
wait_for "select sourcesequence>=$((seq_before + 2)) from hoststacklinks" t
test "$(db "select count(*) from hoststackholds where reason='Storage'")" = 1
test "$(db "select count(*) from hoststackattempts where permitusedat is not null")" = "$before"
test "$(db 'select confirmedreleaseid from hoststacklinks')" = "$prior_release"
proof >/run/post-veto
cmp /run/pre-veto /run/post-veto
echo 'Live secret substitution denied and worker access preserved across restoration passed'
# The operator must replace the unsafe ID, revalidate the mapping and then
# admit the fresh set. Neither restoring the bytes nor replacing the ID can
# implicitly clear a recorded break, even after an ordinary observation.
request 200 GET "$src/approvals"
decision=$(jq -er .deployment /run/body)
request 204 DELETE "$src/deployment-authorization" -d "{\"decisionId\":\"$decision\"}"
request 409 POST "$src/relink" -d '{"revalidate":true}'
unsafe=$(web)
cli up -d --no-build --force-recreate --no-deps web
test "$(web)" != "$unsafe"
test "$(worker)" = "$stable"
wait_inventory
seq_before=$(db 'select sourcesequence from hoststacklinks')
db 'update hoststacklinks set nextsourcecheck=now()' >/dev/null
wait_for "select sourcesequence>=$((seq_before + 2)) from hoststacklinks" t
# Both the first ID and the new ID started without a verified attachment.
# Leave the stable worker up. As the fixture operator, retire only web.
wait_for "select count(*) from hoststackholds where reason='Storage' and containerid in ('$unsafe','$(web)')" 2
test "$(db "select dockercontainerid from containers where verified_stack_owner(containers)='$stack'")" = "${stable%% *}"
request 409 POST "$src/relink" -d '{"revalidate":true}'
cli rm --stop --force web
wait_for "select count(*) from containers where stack='family_photos'" 1
# Inventory removal is a hint. Let the independent membership scan retire
# the prior candidate before issuing a one-use review of the remaining IDs.
seq_before=$(db 'select sourcesequence from hoststacklinks')
db 'update hoststacklinks set nextsourcecheck=now()' >/dev/null
wait_for "select sourcesequence>=$((seq_before + 2)) from hoststacklinks" t
wait_for "select count(*) from hoststackholds where reason='Candidate' and service='web'" 0
test "$(worker)" = "$stable"
post "$src/relink" '{"revalidate":true}'
remediation=$(jq -er .reviewId /run/body)
post "$src/relink" "{\"revalidate\":true,\"reviewId\":\"$remediation\"}"
test "$(db "select count(*) from hoststackholds where reason='Storage'")" = 0
test "$(worker)" = "$stable"
test "$(db "select dockercontainerid from containers where verified_stack_owner(containers)='$stack'")" = "${stable%% *}"
cli up -d --no-build --no-deps web
wait_inventory
test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack' and dockercontainerid='$(web)'")" = 0
proof >/run/prior-remediation
consent Admit
test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 2
test "$(db 'select confirmedreleaseid from hoststacklinks')" = "$prior_release"
proof >/run/after-remediation
cmp /run/prior-remediation /run/after-remediation
post "$src/review" '{"$type":"Comparison"}'
jq -e '.changedFiles|index("compose.yaml")!=null' /run/body >/dev/null
echo 'Storage remediation and separate fresh membership review passed'
detach
# The new link has a private consumer. The original CLI keeps its default.
sed -i '/REV: two/a\      MESSAGE: ${BANNER:-unbound}' /srv/compose/photos/compose.yaml
cli up -d --no-build
cli stop worker
stable=$(worker)
wait_inventory
proof >/run/before
route=platforms/$platform/unmanaged-compose-projects/family_photos
body=$(jq -cn --argjson s "$selection" '{name:"family_photos",stackSource:"Host",spec:$s,importKind:"ComposeProject"}')
post "$route/import-draft" "$body"
fingerprint=$(jq -er .previewFingerprint /run/body)
post "$route/import" "$(jq -cn --argjson s "$body" --arg f "$fingerprint" '$s+{previewFingerprint:$f,importSensitiveEnvironmentAsSecrets:false,tagIds:[]}')"
prior=$stack
stack=$(jq -er .id /run/body)
test "$stack" != "$prior"
src=stacks/$stack/host-source
proof >/run/after
cmp /run/before /run/after
test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 2
test "$(db 'select count(*) from hoststacksnapshots')" = 0
post "$src/review" '{"$type":"Comparison"}'
jq -e '(.automaticMembership or .deploymentAuthorized)|not' /run/body >/dev/null
off
# A scheduled scan must notice a change without calling a manual review.
cp /srv/compose/photos/compose.yaml /run/prior
echo '# external change' >>/srv/compose/photos/compose.yaml
db "update hoststacklinks set nextsourcecheck=now()" >/dev/null
wait_for "select sourcestate from hoststacklinks" Changed
cat /run/prior >/srv/compose/photos/compose.yaml
db "update hoststacklinks set nextsourcecheck=now()" >/dev/null
wait_for "select sourcestate from hoststacklinks" Unchanged
echo 'External edit and return detected by leased worker passed'
first=$(web)
cli up -d --no-build --force-recreate web
test "$(web)" != "$first"
test "$(worker)" = "$stable"
wait_inventory
wait_for "select count(*) from hoststackholds where reason='Candidate'" 1
test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 1
request 200 PUT "$src/ownership" -d '{"action":"Admit","acknowledge":false}'
stale=$(jq -er .reviewId /run/body)
first=$(web)
cli up -d --no-build --force-recreate web
test "$(web)" != "$first"
wait_inventory
request 409 PUT "$src/ownership" -d "{\"action\":\"Admit\",\"acknowledge\":true,\"reviewId\":\"$stale\"}"
test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 1
# Hold the activation transaction while independent readers use the
# already committed reservation. Never stall the inventory writer.
hold_membership() {
    psql -v ON_ERROR_STOP=1 >/dev/null <<'SQL'
CREATE SEQUENCE guest_admission;
CREATE FUNCTION guest_pause_member() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM nextval('guest_admission');
    FOR i IN 1..300 LOOP
        IF (SELECT last_value FROM guest_admission)=2 THEN RETURN NEW; END IF;
        PERFORM pg_sleep(0.1);
    END LOOP;
    RAISE EXCEPTION 'membership barrier timed out';
END $$;
CREATE TRIGGER guest_admit BEFORE UPDATE OF suspended ON hoststackmembers
    FOR EACH ROW WHEN (OLD.suspended AND NOT NEW.suspended AND NEW.service='web')
    EXECUTE FUNCTION guest_pause_member();
SQL
}
check_membership() {
    wait_for 'select is_called from guest_admission' t
    pending=$(web)
    test "$(db "select count(*) from hoststackmembers where suspended and containerid='$pending' and retiredat is null")" = 1
    (
        token=$reader_token
        request 200 GET "stacks/$stack/data"
        jq -e --arg worker "${stable%% *}" '(.containers|length)==1 and .containers[0].id==$worker' /run/body >/dev/null
        request 404 GET "stacks/$stack/containers/$pending/inspect"
        request 200 GET "stacks/$stack/containers/${stable%% *}/inspect"
    )
    request 200 GET "platforms/$platform/containers"
    jq -e --arg id "$pending" --arg stack "$stack" 'any(.containers[]; .containerId==$id and .stackId==null and .projectStackId==$stack and .canImportStack!=true)' /run/body >/dev/null
    test "$(db 'select last_value from guest_admission')" = 1
    db "select setval('guest_admission',2)" >/dev/null
    if [ "$1" = Strict ]; then wait "$admitting"; fi
    db 'drop trigger guest_admit on hoststackmembers; drop function guest_pause_member(); drop sequence guest_admission' >/dev/null
    echo "$1 pending membership denied Stack-only access and kept worker and Platform controls passed"
}
admin_token=$token
operator_session stack-only
reader_token=$token
token=$admin_token
hold_membership
consent Admit &
admitting=$!
check_membership Strict
test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 2
echo 'Strict replacement, stale review rejection and two verified members passed'
cli up -d --no-build --force-recreate web
test "$(worker)" = "$stable"
wait_inventory
# Declining one web ID must survive another CLI recreation of that slot.
# A policy change cannot bypass the hold. A separate exact review can clear it.
declined=$(web)
wait_for "select count(*) from hoststackholds where reason='Candidate' and containerid='$declined'" 1
consent Decline
cli up -d --no-build --force-recreate web
test "$(web)" != "$declined"
test "$(worker)" = "$stable"
wait_inventory
wait_for "select count(*) from hoststackholds where reason='Candidate' and containerid='$(web)'" 1
test "$(db "select count(*) from hoststackholds where reason='Declined' and containerid='$declined'")" = 1
request 409 PUT "$src/ownership" -d '{"action":"Automatic","acknowledge":false}'
test "$(db "select dockercontainerid from containers where verified_stack_owner(containers)='$stack'")" = "${stable%% *}"
consent Admit
test "$(db "select count(*) from hoststackholds where reason='Declined'")" = 0
test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 2
echo 'Declined slot retained across recreation and refused Automatic until exact review passed'
consent Automatic
off
hold_membership
first=$(web)
cli up -d --no-build --force-recreate web
test "$(web)" != "$first"
test "$(worker)" = "$stable"
wait_inventory
check_membership Automatic
wait_for "select count(*) from containers where verified_stack_owner(containers)='$stack'" 2
test "$(db "select count(*) from hoststackmembers where proof='Automatic' and not suspended and retiredat is null")" = 1
off
echo 'Running and stopped reimport and Automatic CLI replacement with deployments off passed'
binding_body='{"name":"BANNER","source":{"kind":"Variable","value":"guest-only-bound"}}'
post "resourceBindings/Stack/$stack" "$binding_body"
binding=$(jq -er '.entries[]|select(.name=="BANNER")|.id' /run/body)
remove_binding=$(jq -ce '.entries[]|select(.name=="BANNER")|{expected:.revision,inherited:.inheritedRevision}' /run/body)
consent Deployment
# The source has a working fallback. A missing approved destination must
# invalidate both the outstanding review and preparation of another one.
op=$(uuid)
deployment_review 200 "$op"
review=$(jq -er .reviewId /run/body)
previous_web=$(web)
request 200 DELETE "resourceBindings/Stack/$stack/$binding" -d "$remove_binding"
request 409 POST stacks/apply -d "$(jq -cn --arg s "$stack" --arg h "$review" --arg op "$op" '{id:$s,host:{operationId:$op,reviewId:$h,acknowledge:true}}')"
deployment_review 409 "$(uuid)"
test "$previous_web" = "$(web)"
test "$(db "select count(*) from hoststackattempts where operationkey='$op' and permitusedat is not null")" = 0
echo 'Revoked binding refused despite a valid Compose fallback passed'
request 200 GET "$src/approvals"
decision=$(jq -er .deployment /run/body)
request 204 DELETE "$src/deployment-authorization" -d "{\"decisionId\":\"$decision\"}"
post "resourceBindings/Stack/$stack" "$binding_body"
consent Deployment
deploy
test "$(revision)" = two
test "$(docker exec family_photos-web-1 /bin/busybox env | grep '^MESSAGE=')" = MESSAGE=guest-only-bound
cmp /run/prior /srv/compose/photos/compose.yaml
echo 'Stack binding and deployment with independently enabled Automatic passed'
request 200 GET "$src/approvals"
grant=$(jq -er .automatic /run/body)
request 204 DELETE "$src/ownership/grant" -d "{\"decisionId\":\"$grant\"}"
request 200 GET "$src/approvals"
decision=$(jq -er .deployment /run/body)
request 204 DELETE "$src/deployment-authorization" -d "{\"decisionId\":\"$decision\"}"
deployment_review 409 "$(uuid)"
detach
selection=$(echo "$selection" | jq -Mc '.rootId="reports"|.projectDirectory="reports"|.projectName="reports"')
request 200 GET "platforms/$platform/host-stack-roots"
jq -e 'any(.roots[]; .id=="reports" and .canLink and (.canEdit|not) and .canDeploy)' /run/body >/dev/null
post "$projects" "$(jq -cn --argjson s "$selection" '{rootId:"reports",selection:$s}')"
link=$(jq -er .linkReviewId /run/body)
post stacks "$(jq -cn --argjson s "$selection" --arg l "$link" --arg p "$platform" '{name:"reports",stackSource:"Host",spec:$s,hostReviewId:$l,platformId:$p}')"
stack=$(jq -er .id /run/body)
src=stacks/$stack/host-source
sha256sum /srv/readonly/reports/compose.yaml >/run/initial
post "$src/review" '{"$type":"Comparison"}'
file=$(jq -er '.fileIds[0]' /run/body)
post "$src/file" "{\"fileId\":\"$file\"}"
jq -e '.writable==false' /run/body >/dev/null
off
consent Deployment
for denied in without-apply without-deploy without-source; do
    (
        operator_session "$denied"
        deployment_review 403 "$(uuid)"
    )
done
test -z "$(docker ps --all -q --filter label=com.docker.compose.project=reports)"
(
    # Grant this Stack to the same operator previously denied host binds.
    actor=$(cat /run/deployer-id)
    token=$(jq -er .accessToken /run/deployer)
    db "insert into resourceaccesses(id,actorid,permissionlevel,resourceid,resourcetype,specificpermissions)
        values(uuidv7(),'$actor',4,'$stack',2,131076)" >/dev/null
    request 403 PUT "$src/ownership" -d '{"action":"Automatic","acknowledge":false}'
    request 403 PUT "$src/deployment-authorization" -d '{"action":"Deployment","acknowledge":false}'
    deploy
)
echo 'Operator deployment with every required grant and three independent denials passed'
test "$(docker inspect -f '{{.State.Status}}' reports-server-1)" = running
sha256sum -c /run/initial
echo 'Read-only source deployment with independent consent passed'
# Load both scripts before Compose creates any private bridge interfaces.
. /host-stack-review.sh
. /host-stack-cli.sh
review_cases

# Reimport used Strict. Enable a fresh, explicit network exception.
# Remove all members and replace the network while observation is lost.
# Even matching names, images and retained storage cannot bridge that gap.
offline_turnover() {
    local project stack src rule review prior generation web_before worker_before seq
    project=limits_test
    stack=$(db "select stackid from hoststacklinks where project='$project'")
    generation=$(db "select generation from hoststacklinks where stackid='$stack'")
    src=stacks/$stack/host-source
    rule='{"action":"Automatic","acknowledge":false,"maxReplicasPerService":2,"allowDefaultNetworkReplacement":true}'
    request 200 PUT "$src/ownership" -d "$rule"
    review=$(jq -er .reviewId /run/body)
    request 200 PUT "$src/ownership" -d "$(echo "$rule" | jq -Mc --arg id "$review" '.acknowledge=true|.reviewId=$id')"
    prior=$(docker network inspect limits_test_default -f '{{.Id}}')
    web_before=$(docker inspect limits_test-web-1 -f '{{.Id}}')
    worker_before=$(docker inspect limits_test-worker-1 -f '{{.Id}}')
    case "$executor" in
        direct | edge) stop_guest_agent ;;
        native) kill -KILL "$guest_core"; wait "$guest_core" || true ;;
        packaged) docker kill core >/dev/null; wait "$guest_core" || true ;;
    esac
    (
        cd /srv/compose/limits_test
        env -i HOME=/root PATH="$PATH" DOCKER_HOST="$DOCKER_HOST" COMPOSE_DISABLE_ENV_FILE=1 docker compose --progress quiet -p limits_test -f compose.yaml down
        env -i HOME=/root PATH="$PATH" DOCKER_HOST="$DOCKER_HOST" COMPOSE_DISABLE_ENV_FILE=1 docker compose --progress quiet -p limits_test -f compose.yaml up -d --no-build
    )
    test "$prior" != "$(docker network inspect limits_test_default -f '{{.Id}}')"
    test "$web_before" != "$(docker inspect limits_test-web-1 -f '{{.Id}}')"
    test "$worker_before" != "$(docker inspect limits_test-worker-1 -f '{{.Id}}')"
    docker exec limits_test-worker-1 /bin/busybox test -f /state/retained
    case "$executor" in
        direct | edge) launch_guest_agent ;;
        native | packaged) launch_guest_core ;;
    esac
    wait_for "select status from platforms where id='$platform'" Online
    wait_for "select count(*) from hoststackholds where generation='$generation' and reason='Candidate'" 2
    for _ in 1 2; do
        seq=$(db "select sourcesequence from hoststacklinks where generation='$generation'")
        db "update hoststacklinks set nextsourcecheck=now() where generation='$generation'" >/dev/null
        wait_for "select sourcesequence>=$((seq+2)) from hoststacklinks where generation='$generation'" t
        test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 0
        test "$(db "select count(*) from hoststackmembers where generation='$generation' and retiredat is null and not suspended")" = 0
        test "$(db "select count(*) from hoststackdecisions where generation='$generation' and kind='Automatic' and revokedat is null")" = 1
    done
    echo 'Full offline turnover held through two complete checks with the network exception passed'
}
offline_turnover

# Last in the disposable guest. Hold the settlement transaction *after*
# the real Engine command. Terminate Core before its commit or response.
# Keep the same database, daemon, filesystem and signing keys on restart.
test -f /run/citadel-disposable-guest
test "$PGHOST" = /run/pg && test "$PGDATABASE" = citadel_update_test_core
test "$DOCKER_HOST" = unix:///run/docker.sock
mkdir -m 755 /srv/compose/lost_ack
cat >/srv/compose/lost_ack/compose.yaml <<'YAML'
services:
  probe:
    image: host-source:fixture
    pull_policy: never
    command: ["/bin/busybox","sleep","900"]
    network_mode: none
YAML
chmod 644 /srv/compose/lost_ack/compose.yaml
selection='{"$type":"Host","projectName":"lost_ack","rootId":"apps","projectDirectory":"lost_ack","composePaths":["compose.yaml"],"envMode":"None"}'
projects=platforms/$platform/host-stack-projects
post "$projects" "$(jq -cn --argjson s "$selection" '{rootId:"apps",selection:$s}')"
link=$(jq -er .linkReviewId /run/body)
post stacks "$(jq -cn --argjson s "$selection" --arg l "$link" --arg p "$platform" '{name:"lost_ack",stackSource:"Host",spec:$s,hostReviewId:$l,platformId:$p}')"
stack=$(jq -er .id /run/body)
src=stacks/$stack/host-source
consent Deployment
op=$(uuid)
deployment_review 200 "$op"
review=$(jq -er .reviewId /run/body)
body=$(jq -cn --arg s "$stack" --arg h "$review" --arg op "$op" '{id:$s,host:{operationId:$op,reviewId:$h,acknowledge:true}}')
psql -v ON_ERROR_STOP=1 >/dev/null <<'SQL'
CREATE FUNCTION guest_pause_confirmation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_sleep(120);
    RETURN NEW;
END $$;
CREATE TRIGGER guest_settlement BEFORE UPDATE OF decision ON hoststackattempts
    FOR EACH ROW WHEN (NEW.decision='Confirmed') EXECUTE FUNCTION guest_pause_confirmation();
SQL
curl -s --max-time 150 -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
    "$base/stacks/apply" -d "$body" -o /run/lost-reply &
client=$!
wait_for "select count(*) from pg_stat_activity where datname=current_database() and wait_event='PgSleep' and query ilike '%hoststackattempts%'" 1
only_dispatch="select count(*) from hoststackattempts where operationkey='$op' and permitusedat is not null and settledat is null"
test "$(db "$only_dispatch")" = 1
test "$(docker inspect -f '{{.State.Running}}' lost_ack-probe-1)" = true
running=$(docker inspect -f '{{.Id}} {{.State.StartedAt}}' lost_ack-probe-1)
for pass in 1 2; do
    if [ "$executor" = packaged ]; then
        docker kill core >/dev/null
    else
        kill -KILL "$guest_core"
    fi
    wait "$guest_core" || true
    if [ "$pass" = 1 ]; then
        wait "$client" || true
        # The sleeping backend is the private test fixture's settlement.
        # Cancel it before releasing this barrier so it cannot commit.
        db "select pg_cancel_backend(pid) from pg_stat_activity where datname=current_database() and wait_event='PgSleep' and query ilike '%hoststackattempts%'" >/dev/null
        db 'drop trigger guest_settlement on hoststackattempts; drop function guest_pause_confirmation()' >/dev/null
    fi
    launch_guest_core
    wait_for "select status from platforms where id='$platform'" Online
    post stacks/apply "$body"
    jq -e '.[-1].hostDecision=="In progress"' /run/body >/dev/null
    post "$src/review" "$(echo "$body" | jq -c '.host | {"$type":"Status",operationId,reviewId}')"
    jq -e --arg op "$op" '."$type"=="Deployment" and .operationId==$op and .outcome=="In progress" and .reviewId==null' /run/body >/dev/null
    request 409 POST stacks/apply -d "$(echo "$body" | jq -Mc --arg id "$(uuid)" '.host.reviewId=$id')"
    request 200 GET "stacks/$stack"
    request 409 POST "stacks/$stack/unmanage" -d "$(jq -Mc '{rowVersion,projectName:"lost_ack"}' /run/body)"
    test "$(db "$only_dispatch")" = 1
    test "$(db "select confirmedreleaseid is null from hoststacklinks where stackid='$stack'")" = t
    test "$(docker inspect -f '{{.Id}} {{.State.StartedAt}}' lost_ack-probe-1)" = "$running"
done
echo 'Lost acknowledgement across two Core restarts blocked replay and removal passed'
echo "HOST_JOURNEY_PASSED $executor"
