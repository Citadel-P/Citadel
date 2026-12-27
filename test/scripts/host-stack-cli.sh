#!/bin/sh
# Sourced exclusively by host-stack-journey.sh inside the disposable guest.
test "$PPID" = 1 && test -f /run/citadel-disposable-guest && test "$PGHOST" = /run/pg || exit 1
test "$DOCKER_HOST" = unix:///run/docker.sock && test "$(ls /sys/class/net)" = lo || exit 1
docker tag host-source:fixture citadel-host-test:1
unset MODE EXAMPLE COMPOSE_PROJECT_NAME COMPOSE_FILE COMPOSE_ENV_FILES COMPOSE_PROFILES
native() {
    env -i PATH="$PATH" HOME=/root DOCKER_HOST="$DOCKER_HOST" docker compose --progress quiet -p "$proj" \
        --env-file "$first_env" --env-file "$last_env" -f deploy/compose.yaml -f ops/override.yaml "$@"
}
compare_mirror() (
    set -eu
    CITADEL_TEST_SELECTION=$(echo "$selection" | jq -c 'del(."$type")')
    # Match the executor's filesystem permissions for the offline capture.
    set -- /usr/bin/host_mirror
    if [ "$executor" = packaged ]; then set -- gosu 65532:0 "$@"; fi
    CITADEL_STACK_HOST_ROOTS="$comparison_roots" CITADEL_TEST_SELECTION="$CITADEL_TEST_SELECTION" \
        "$@" --ignored --exact stacks::host_sources::tests::compare_native_compose_mirror >/run/comparison
    grep -q '1 passed; 0 failed' /run/comparison
    echo "Private mirror and every native service hash matched for $proj passed"
)
round_trip() (
    set -eu
    umask 022
    proj=$1
    base_dir=$2
    mode=$3
    echo "CLI compatibility $proj $base_dir $mode"
    mkdir -p "/srv/compose/$proj"
    cd "/srv/compose/$proj"
    mkdir -p deploy/data data env ops shared 'file area'
    mkdir -p 'assets $one' "$PWD/long" "/srv/citadel-data/apps/$proj/media"
    printf 'literal' >'assets $one/marker'
    printf 'absolute' >"/srv/citadel-data/apps/$proj/media/marker"
    printf 'MODE=one\nINPUT=first\nEARLY=${INPUT}\nEMPTY=\n' >env/first.env
    printf 'MODE=two\nINPUT=last\nLATE=${INPUT}\n' >env/last.env
    printf 'LEVEL=nested\n' >deploy/app.env
    printf 'LEVEL=root\n' >app.env
    printf 'RAW=$EXAMPLE\n' >'app$.env'
    cp 'app$.env' 'deploy/app$.env'
    printf 'MODE=unrelated\n' >.env
    printf 'nested' >deploy/data/marker
    printf 'root' >data/marker
    printf 'read only' >'file area/NOTICE'
    cat >deploy/compose.yaml <<'YAML'
name: suggested
services:
  web:
    image: citadel-host-test:1
    command: ["/bin/busybox","sleep","900"]
    stop_grace_period: 1s
    pull_policy: never
    networks:
      default:
        aliases: [files]
    ports: ["127.0.0.1::81","82/udp"]
    expose: [90]
    env_file:
      - ./app.env
      - path: ./app$$.env
        format: raw
      - path: ./missing.env
        required: false
    environment:
      MODE: "${MODE:?set MODE}"
      LITERAL: "$$EXAMPLE"
      # A later file must not retroactively change the earlier expansion.
      ORDER: "${EARLY}/${LATE}/${INPUT}"
      DEFAULTS: "${EMPTY-unused}/${EMPTY:-fallback}/${UNSET_VAR:-${INPUT}}"
      ALTERNATES: "${EMPTY+set}/${EMPTY:+nonempty}/${UNSET_VAR+set}"
      MULTILINE: "first\nsecond"
      REV: one
    volumes:
      - ./data:/data
  worker:
    image: citadel-host-test:1
    command: ["/bin/busybox","sleep","900"]
    stop_grace_period: 1s
    pull_policy: never
    volumes: [state:/state]
  optional:
    image: citadel-host-test:1
    command: ["/bin/busybox","sleep","900"]
    profiles: [extras]
    pull_policy: never
volumes:
  state: {}
YAML
    first_env=./env/first.env
    last_env=./env/last.env
    if [ "$base_dir" = nested ]; then
        set --
        level=nested
        prefix=..
        source_dir=$PWD/deploy/data
    else
        set -- --project-directory .
        level=root
        prefix=.
        source_dir=$PWD/data
    fi
    if [ "$mode" = one ]; then
        first_env=./env/last.env
        last_env=./env/first.env
    fi
    cat >ops/override.yaml <<YAML
services:
  web:
    volumes:
      - ./data:/data:ro
      - "$prefix/file area/NOTICE:/notice:ro"
      - "$prefix/shared:/shared:rw"
      - '$prefix/assets \$\$one:/dollar:ro'
      - /srv/citadel-data/apps/$proj/media:/media:ro
      - {type: bind, source: $prefix/long, target: /long_true, bind: {create_host_path: true}}
      - {type: bind, source: $prefix/long, target: /long_false, bind: {create_host_path: false}}
      - {type: bind, source: $prefix/long, target: /long_empty, bind: {}}
      - {type: bind, source: $prefix/long, target: /long_absent}
YAML
    native "$@" config --quiet
    docker compose --env-file "$first_env" --env-file "$last_env" -f deploy/compose.yaml -f ops/override.yaml "$@" config --format json >/run/suggested
    jq -e '.name=="suggested"' /run/suggested >/dev/null
    native "$@" --profile extras config --services | grep -qx optional
    native "$@" config --format json >/run/native-model
    jq -e --arg m "$mode" --arg l "$level" --arg d "$source_dir" '.services.web.environment as $e |
        .name!="suggested" and $e.MODE==$m and $e.LEVEL==$l and .services.optional==null and any(.services.web.volumes[]; .source==$d and .read_only)' /run/native-model >/dev/null
    native "$@" config --hash '*' | sort >/run/native-hash
    native "$@" up -d --no-build
    service=$proj-web-1
    fingerprint_runtime() {
        # Docker serializes mount points from a map. Compare the entire
        # records canonically, preserving the service and target for each.
        docker inspect "$service" "$proj-worker-1" | jq -MceS '
            if length != 2 then error("Missing service") else
            map([.Id,.State.StartedAt,.RestartCount,(.Mounts|sort_by(.Destination))]) end'
        docker network inspect --format '{{.Id}}' "${proj}_default"
        docker volume inspect --format '{{.Mountpoint}} {{.CreatedAt}}' "${proj}_state"
        sha256sum deploy/compose.yaml ops/override.yaml
    }
    docker inspect "$service" | jq -e --arg level "$level" --arg mode "$mode" --arg source "$source_dir" '
         .[0] | any(.Mounts[]; .Source==$source and .Destination=="/data" and (.RW|not)) and
         (.Config.Env | contains(["LEVEL="+$level,"MODE="+$mode,"LITERAL=$EXAMPLE","RAW=$EXAMPLE","MULTILINE=first\nsecond"]))' >/dev/null
    case "$mode" in
        two) winning=last ;;
        one) winning=first ;;
    esac
    docker inspect "$service" | jq -e --arg v "$winning" '
        .[0].Config.Env | contains(["ORDER=first/last/"+$v,"DEFAULTS=/fallback/"+$v,"ALTERNATES=set//"])' >/dev/null
    test "$(docker exec "$service" /bin/busybox cat /data/marker)" = "$level"
    test "$(docker exec "$service" /bin/busybox cat /notice)" = 'read only'
    ! docker exec "$service" /bin/busybox touch /data/readonly 2>/dev/null || exit 1
    docker exec "$service" /bin/busybox touch /shared/ok
    test -f shared/ok
    test "$(docker exec "$service" /bin/busybox cat /dollar/marker)" = literal
    test "$(docker exec "$service" /bin/busybox cat /media/marker)" = absolute
    for target in long_true long_false long_empty long_absent; do
        docker exec "$service" /bin/busybox touch "/$target/$target"
        test -f "long/$target"
    done
    fingerprint_runtime >/run/initial
    sleep 1
    start=$(date +%s)
    # Bound the independent event evidence with two known creates. A gap
    # or a truncated Docker history must fail the no-op check.
    before_id=$(docker create --network none citadel-host-test:1 /bin/busybox true)
    native "$@" up -d --no-build
    wait_for "select count(*) from containers where stack='$proj'" 2
    selection=$(jq -cn --arg p "$proj" --arg base "$base_dir" --arg first "${first_env#./}" --arg last "${last_env#./}" \
        '{"$type":"Host",projectName:$p,rootId:"apps",projectDirectory:$p,composePaths:["deploy/compose.yaml","ops/override.yaml"],
        envMode:"Explicit",envFilePaths:[$first,$last]}+(if $base=="root" then {workingDirectory:"."} else {} end)')
    # Use the same executor preparation path on the exact guest files.
    # The independent CLI above never sees Citadel's temporary overrides.
    compare_mirror
    route=platforms/$platform/unmanaged-compose-projects/$proj
    body=$(jq -cn --argjson s "$selection" '{name:$s.projectName,stackSource:"Host",spec:$s,importKind:"ComposeProject"}')
    post "$route/import-draft" "$body"
    fingerprint=$(jq -er .previewFingerprint /run/body)
    post "$route/import" "$(jq -cn --argjson s "$body" --arg f "$fingerprint" '$s+{previewFingerprint:$f,importSensitiveEnvironmentAsSecrets:false,tagIds:[]}')"
    stack=$(jq -er .id /run/body)
    src=stacks/$stack/host-source
    request 409 POST "$src/review" -d "{\"operationId\":\"$(uuid)\"}"
    consent Deployment
    deploy
    deploy
    native "$@" ps --all -q >/run/ids
    test "$(wc -l </run/ids)" -eq 2
    native "$@" up -d --no-build
    fingerprint_runtime >/run/final
    cmp /run/initial /run/final
    native "$@" config --hash '*' | sort >/run/final-hash
    cmp /run/native-hash /run/final-hash
    native "$@" config --format json >/run/final-model
    cmp /run/native-model /run/final-model
    after_id=$(docker create --network none citadel-host-test:1 /bin/busybox true)
    sleep 1
    docker events --since "$start" --until "$(date +%s)" --filter type=container --format '{{json .}}' >/run/events
    jq -se --arg p "$proj" --arg a "$before_id" --arg b "$after_id" '
        any(.[]; .Actor.ID==$a and .Action=="create") and
        any(.[]; .Actor.ID==$b and .Action=="create") and
        all(.[]; .Actor.Attributes["com.docker.compose.project"]!=$p)' /run/events >/dev/null
    docker rm "$before_id" "$after_id" >/dev/null
    echo "CLI compatibility $proj stable across native, two reviewed Applies and native up"
    # Compare original CLI and fresh mirrors through a real replacement.
    # This subshell scopes the helpers to the current project.
    web() { docker inspect -f '{{.Id}}' "$service"; }
    worker() { docker inspect -f '{{.Id}} {{.State.StartedAt}}' "$proj-worker-1"; }
    revision() { docker exec "$service" /bin/busybox env | sed -n 's/^REV=//p'; }
    restricted() {
        wait_for "select count(*) from containers where stack='$proj' and dockercontainerid='$(web)'" 1
        wait_for "select count(*) from hoststackholds where reason='Candidate' and containerid='$(web)'" 1
        test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 1
        test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack' and dockercontainerid='$(web)'")" = 0
    }
    unchanged() {
        fingerprint_runtime >/run/saved
        native "$@" up -d --no-build
        fingerprint_runtime >/run/current
        cmp /run/saved /run/current
        test "$(worker)" = "$stable"
    }
    release=$(db "select confirmedreleaseid from hoststacklinks where stackid='$stack'")
    test -n "$release"
    if [ "$proj" = photos_test ]; then
        # The same inode and mtime do not authorize a change to an approved
        # dependency or to the last file in an ordered override set.
        for input in deploy/app.env ops/override.yaml; do
            post "$src/review" '{}'
            op=$(uuid)
            post "$src/review" "{\"operationId\":\"$op\"}"
            handle=$(jq -er .reviewId /run/body)
            confirm=$(jq -cn --arg s "$stack" --arg h "$handle" --arg op "$op" '{id:$s,host:{operationId:$op,reviewId:$h,acknowledge:true}}')
            cp -p "$input" /run/unchanged
            case "$input" in
                deploy/app.env) printf 'LEVEL=edited\n' >"$input" ;;
                ops/override.yaml) printf '    environment: {REV: changed}\n' >>"$input" ;;
            esac
            touch -r /run/unchanged "$input"
            cp "$input" /run/changed
            request 409 POST stacks/apply -d "$confirm"
            cmp "$input" /run/changed
            test "$(db "select count(*) from hoststackattempts where operationkey='$op' and permitusedat is not null")" = 0
            test "$(db "select confirmedreleaseid from hoststacklinks where stackid='$stack'")" = "$release"
            cat /run/unchanged >"$input"
            touch -r /run/unchanged "$input"
            fingerprint_runtime >/run/after-refusal
            cmp /run/initial /run/after-refusal
        done
        echo 'Constant-mtime dependency and final override changes blocked before dispatch passed'
    fi
    first=$(web)
    stable=$(worker)
    cp deploy/compose.yaml /run/version-one
    sed -i 's/REV: one/REV: two/' deploy/compose.yaml
    cp deploy/compose.yaml /run/version-two
    # Observe the operator's edit first. A pending observation that changes
    # the semantic revision between preview and confirmation must reject it.
    post "$src/review" '{}'
    jq -e '.changedFiles|index("deploy/compose.yaml")!=null' /run/body >/dev/null
    deploy
    test "$(web)" != "$first"
    test "$(revision)" = two
    test "$(docker exec "$service" /bin/busybox cat /data/marker)" = "$level"
    restricted
    consent Admit
    unchanged "$@"
    second=$(web)
    native "$@" up -d --no-build --force-recreate web
    test "$(web)" != "$second"
    restricted
    consent Admit
    printf changed >"$source_dir/marker"
    deploy "$release"
    cmp /run/version-two deploy/compose.yaml
    test "$(revision)" = one
    test "$(docker exec "$service" /bin/busybox cat /data/marker)" = changed
    test "$(worker)" = "$stable"
    restricted
    cat /run/version-one >deploy/compose.yaml
    unchanged "$@"
    echo "CLI compatibility $proj update, Strict replacement, live data and rollback passed"
    # Detach before inducing known churn with CLI-only changes. Both
    # controls use existing sources and the same preloaded guest image.
    request 200 GET "stacks/$stack"
    request 204 POST "stacks/$stack/unmanage" -d "$(jq -c --arg p "$proj" '{rowVersion,projectName:$p}' /run/body)"
    for control in flag label; do
        if [ "$control" = flag ]; then
            echo "services: {web: {volumes: [{type: bind, source: $prefix/long, target: /long_true, bind: {create_host_path: false}}]}}" >/run/churn.yaml
        else
            echo 'services: {web: {labels: {example.test/control: changed}}}' >/run/churn.yaml
        fi
        old=$(web)
        native "$@" -f /run/churn.yaml up -d --no-build
        test "$(web)" != "$old"
        test "$(worker)" = "$stable"
        old=$(web)
        native "$@" up -d --no-build
        test "$(web)" != "$old"
        test "$(worker)" = "$stable"
    done
    echo "CLI compatibility $proj creation and label churn controls passed"
)
round_trip photos_test nested two
round_trip photos_next nested two
round_trip root_first root two
round_trip root_last root one
# Only an immutable consumer can receive a secret. Push a synthetic
# preloaded image inside the guest, then stop the registry before review.
private_environment() (
    set -eu
    echo "Guest checking pinned image and private environment"
    cat >/run/registry.yml <<'END'
version: 0.1
log:
  level: error
storage:
  filesystem:
    rootdirectory: /run/registry
http:
  addr: 127.0.0.1:5000
END
    docker-registry serve /run/registry.yml >/run/reg.log 2>&1 &
    registry=$!
    for _ in $(seq 1 32); do
        curl -sf http://127.0.0.1:5000/v2/ >/dev/null && break
        sleep .25
    done
    image=127.0.0.1:5000/busybox:fixture
    docker tag host-source:fixture "$image"
    docker push -q "$image" >/dev/null
    pinned=$(docker inspect --type=image "$image" | jq -er '.[0].RepoDigests[]|select(startswith("127.0.0.1:5000/busybox@sha256:"))')
    kill "$registry"
    wait "$registry" || true
    umask 022
    proj=private_test
    # Keep canaries inside the networkless guest. Never print their values or
    # pass them on a command line, including on an assertion failure.
    openssl rand -hex 32 >/run/comment-canary
    mkdir "/srv/compose/$proj"
    cd "/srv/compose/$proj"
    cat >compose.yaml <<'YAML'
services:
  server:
    image: 127.0.0.1:5000/busybox:fixture
    command: ["/bin/busybox","sleep","900"]
    stop_grace_period: 1s
    network_mode: none
    pull_policy: never
    environment:
      TOKEN: "${PRIVATE_VALUE:?required}"
      MODE: "${MODE:-prod}"
      EMPTY: "${EMPTY?required}"
      ORDER: "${ORDER:?required}"
      FALLBACK: "${UNSET_VAR:-${ALT:-fallback}}"
      EXAMPLE: "$$PRIVATE_VALUE"
YAML
    printf 'EMPTY=early\nORDER=\n' >early.env
    printf 'EMPTY=\nORDER=last\n' >late.env
    { printf '# '; cat /run/comment-canary; } >>compose.yaml
    selection=$(jq -cn --arg p "$proj" '{"$type":"Host",projectName:$p,rootId:"apps",projectDirectory:$p,composePaths:["compose.yaml"],envMode:"Explicit",envFilePaths:["early.env","late.env"]}')
    post "$projects" "$(jq -cn --argjson s "$selection" '{rootId:"apps",selection:$s}')"
    link=$(jq -er .linkReviewId /run/body)
    post stacks "$(jq -cn --argjson s "$selection" --arg l "$link" --arg p "$platform" '{name:$s.projectName,stackSource:"Host",spec:$s,hostReviewId:$l,platformId:$p}')"
    stack=$(jq -er .id /run/body)
    src=stacks/$stack/host-source
    umask 077
    for key in one two; do
        openssl rand -hex 30 >"/run/$key"
    done
    jq -cn --rawfile value /run/one '{name:"HOST_ROTATION",value:($value|rtrimstr("\n"))}' >/run/private-binding
    request 200 POST resourceBindings/secrets --data-binary @/run/private-binding
    secret=$(jq -er .id /run/body)
    post "resourceBindings/Stack/$stack" "$(jq -cn --arg id "$secret" '{name:"PRIVATE_VALUE",source:{kind:"Existing",secretId:$id}}')"
    request 409 PUT "$src/deployment-authorization" -d '{"action":"Deployment","acknowledge":false}'
    test -z "$(docker ps --all -q --filter label=com.docker.compose.project=private_test)"
    sed -i "s|image: $image|image: $pinned|" compose.yaml
    consent Deployment
    deploy
    check_secret() {
        docker exec private_test-server-1 /bin/busybox env | sed -n 's/^TOKEN=//p' >/run/actual
        cmp /run/actual "/run/$1"
        docker inspect private_test-server-1 | jq -e '.[0].Config.Env | contains(["MODE=prod","EMPTY=","ORDER=last"]) and all(.[]; contains("citadel-check-")|not)' >/dev/null
        docker exec private_test-server-1 /bin/busybox env | grep -qx 'FALLBACK=fallback'
        docker exec private_test-server-1 /bin/busybox env | grep -Fxq 'EXAMPLE=$PRIVATE_VALUE'
        if grep -Fqf "/run/$1" /run/body /run/core.log compose.yaml; then exit 1; fi
        if [ -f /run/agent.log ] && grep -Fqf "/run/$1" /run/agent.log; then exit 1; fi
    }
    check_secret one
    wait_for "select count(*) from hoststackholds where reason='Candidate' and containerid='$(docker inspect -f '{{.Id}}' private_test-server-1)'" 1
    request 200 PUT "$src/ownership" -d '{"action":"Admit","acknowledge":false}'
    review=$(jq -er .reviewId /run/body)
    request 200 PUT "$src/ownership" -d "{\"action\":\"Admit\",\"acknowledge\":true,\"reviewId\":\"$review\"}"
    op=$(uuid)
    post "$src/review" "{\"operationId\":\"$op\"}"
    pending=$(jq -er .reviewId /run/body)
    request 200 GET resourceBindings/secrets
    jq -ce --arg s "$secret" --rawfile v /run/two '.secrets[] | select(.id==$s) | {expected:.revision,confirmImpact:true,value:($v|rtrimstr("\n"))}' /run/body >/run/rotate
    request 204 PATCH "resourceBindings/secrets/internal/$secret" --data-binary @/run/rotate
    request 409 POST stacks/apply -d "$(jq -cn --arg s "$stack" --arg h "$pending" --arg op "$op" '{id:$s,host:{operationId:$op,reviewId:$h,acknowledge:true}}')"
    test "$(db "select count(*) from hoststackattempts where operationkey='$op' and permitusedat is not null")" = 0
    check_secret one
    cp compose.yaml /run/pristine
    sed -i 's|sleep|echo|' compose.yaml
    request 409 POST "$src/review" -d "{\"operationId\":\"$(uuid)\"}"
    check_secret one
    if grep -Fqf /run/comment-canary /run/body; then exit 1; fi
    cat /run/pristine >compose.yaml
    deploy
    check_secret two
    post "$src/review" '{"history":true}'
    : >/run/retained
    for table in activityevents stacks stackreleases hoststacklinks hoststackdecisions hoststackreviews hoststackattempts hoststacksnapshots; do
        db "select row_to_json(t) from $table t" >>/run/retained
    done
    test -s /run/retained
    for file in /run/one /run/two /run/comment-canary; do
        if grep -Fqf "$file" /run/body /run/core.log /run/retained; then exit 1; fi
        if [ -f /run/agent.log ] && grep -Fqf "$file" /run/agent.log; then exit 1; fi
    done
    echo 'Stale binding review denied and logs, activity, snapshots and history free of canaries passed'
    echo "Pinned secret rotation and changed consumer veto passed"

    # Keep the distribution server stopped. Seed the published build
    # metadata for the image pushed above. The review must identify this
    # exact registry and digest and must not require a login for never.
    actor=$(db "select createdbyactorid from stacks where id='$stack'")
    repo=$(uuid)
    build=$(uuid)
    run=$(uuid)
    reg=$(uuid)
    db "insert into gitrepositories(id,createdbyactorid,defaultbranch,name,status,syncmode,url)
            values('$repo','$actor','main','Host fixture','Healthy','Manual','https://example.invalid/repo');
        insert into registries(id,configuration,createdbyactorid,name,registryhost,status)
            values('$reg',json_build_object('\$type','Custom'),'$actor','Guest','127.0.0.1:5000','Active');
        insert into buildprojects(id,branch,createdbyactorid,gitrepositoryid,registryid,imagerepository,name,normalizedname,platformid,enabled)
            values('$build','main','$actor','$repo','$reg','busybox','Guest','GUEST','$platform',true);
        insert into buildruns(id,branch,buildprojectid,contextpath,dockerfilepath,gitrepositoryid,gitrepositorynamesnapshot,
            imagerepository,platformsnapshot,projectnamesnapshot,registrysnapshot,status,timeoutseconds,trigger,
            triggeredbyactorid,imagereferences,imagedigest)
            values('$run','main','$build','.','Dockerfile','$repo','Guest','busybox','{}','Guest',
                json_build_object('id','$reg','registryHost','127.0.0.1:5000','associationVersion',1),'Succeeded',
                60,'Manual','$actor',json_build_array('$image'),'${pinned#*@}')" >/dev/null
    umask 022
    proj=published_test
    mkdir "/srv/compose/$proj"
    cd "/srv/compose/$proj"
    cat >compose.yaml <<'YAML'
services:
  server:
    image: host-source:fixture
    command: ["/bin/busybox","sleep","900"]
    stop_grace_period: 1s
    network_mode: none
    pull_policy: never
YAML
    sha256sum compose.yaml >/run/published-yaml
    selection=$(jq -cn --arg proj "$proj" --arg registry "$reg" --arg ref "$pinned" --arg b "$build" --arg r "$run" \
        '{"$type":"Host",projectName:$proj,rootId:"apps",projectDirectory:$proj,composePaths:["compose.yaml"],envMode:"None",
        images:{registryId:$registry,prebuilt:[{service:"server",projectId:$b,runId:$r,reference:$ref}]}}')
    preview=$(jq -cn --argjson s "$selection" '{rootId:"apps",selection:$s}')
    request 403 POST "$projects" -d "$(echo "$preview" | jq -Mc --arg id "$(uuid)" '.selection.images.prebuilt[0].runId=$id')"
    post "$projects" "$preview"
    link=$(jq -er .linkReviewId /run/body)
    post stacks "$(jq -cn --argjson s "$selection" --arg l "$link" --arg p "$platform" '{name:$s.projectName,stackSource:"Host",spec:$s,hostReviewId:$l,platformId:$p}')"
    stack=$(jq -er .id /run/body)
    src=stacks/$stack/host-source
    consent Deployment
    op=$(uuid)
    post "$src/review" "{\"operationId\":\"$op\"}"
    pending=$(jq -er .reviewId /run/body)
    db "update registries set associationversion=associationversion+1 where id='$reg'" >/dev/null
    request 409 POST stacks/apply -d "$(jq -cn --arg s "$stack" --arg h "$pending" --arg op "$op" '{id:$s,host:{operationId:$op,reviewId:$h,acknowledge:true}}')"
    test "$(db "select count(*) from hoststackattempts where operationkey='$op' and permitusedat is not null")" = 0
    test -z "$(docker ps --all -q --filter label=com.docker.compose.project=published_test)"
    request 204 DELETE "$src/deployment-authorization" -d "$(jq -cn --arg id "$(db "select decisionid from hoststackdecisions d join hoststacklinks l using(generation) where l.stackid='$stack' and d.kind='Deployment' and revokedat is null")" '{decisionId:$id}')"
    consent Deployment
    deploy
    test "$(docker inspect published_test-server-1 -f '{{.Config.Image}}')" = "$pinned"
    sha256sum -c /run/published-yaml
    echo 'Published override, changed registry denial and renewed digest consent passed'
)
private_environment
# A vacancy review cannot authorize an intervening native deployment.
# Start the harmless fixture only through the original CLI, then check
# both the durable ledger and an independent sentinel-bounded event log.
vacancy_race() (
    set -eu
    umask 022
    proj=vacancy_test
    mkdir "/srv/compose/$proj"
    cd "/srv/compose/$proj"
    cat >compose.yaml <<'YAML'
services:
  web:
    image: citadel-host-test:1
    pull_policy: never
    network_mode: none
    command: ["/bin/busybox","sleep","900"]
YAML
    selection=$(jq -cn --arg p "$proj" '{"$type":"Host",projectName:$p,rootId:"apps",projectDirectory:$p,composePaths:["compose.yaml"],envMode:"None"}')
    post "platforms/$platform/host-stack-projects" "$(jq -cn --argjson s "$selection" '{rootId:"apps",selection:$s}')"
    link=$(jq -er .linkReviewId /run/body)
    post stacks "$(jq -cn --argjson s "$selection" --arg l "$link" --arg p "$platform" '{name:$s.projectName,stackSource:"Host",spec:$s,hostReviewId:$l,platformId:$p}')"
    stack=$(jq -er .id /run/body)
    src=stacks/$stack/host-source
    cp compose.yaml /run/vacant
    sed -i '/^  web:/a\    deploy: {replicas: 0}' compose.yaml
    request 409 PUT "$src/deployment-authorization" -d '{"action":"Deployment","acknowledge":false}'
    test "$(db "select count(*) from hoststackdecisions d join hoststacklinks l using(generation) where l.stackid='$stack'")" = 0
    cat /run/vacant >compose.yaml
    consent Deployment
    op=$(uuid)
    post "$src/review" "{\"operationId\":\"$op\"}"
    review=$(jq -er .reviewId /run/body)
    env -i HOME=/root PATH="$PATH" DOCKER_HOST="$DOCKER_HOST" COMPOSE_DISABLE_ENV_FILE=1 docker compose --progress quiet -p "$proj" -f compose.yaml up -d --no-build
    service=$proj-web-1
    observed=$(docker inspect --format '{{.Id}} {{.State.StartedAt}}' "$service")
    sleep 1
    start=$(date +%s)
    guard=$(docker create --network none citadel-host-test:1 /bin/busybox true)
    request 409 POST stacks/apply -d "$(jq -cn --arg s "$stack" --arg h "$review" --arg op "$op" '{id:$s,host:{operationId:$op,reviewId:$h,acknowledge:true}}')"
    test "$(db "select count(*) from hoststackattempts where operationkey='$op' and permitusedat is not null")" = 0
    test "$(db "select count(*) from hoststacksnapshots where stackid='$stack'")" = 0
    test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack'")" = 0
    # Stay on this link when a CLI deployment won the vacancy race.
    # An explicit Strict review can grant access without applying anything.
    id=$(docker inspect -f '{{.Id}}' "$service")
    wait_for "select count(*) from hoststackholds where reason='Candidate' and containerid='$id'" 1
    request 200 PUT "$src/ownership" -d '{"action":"Admit","acknowledge":false}'
    admit=$(jq -er .reviewId /run/body)
    request 200 PUT "$src/ownership" -d "{\"action\":\"Admit\",\"acknowledge\":true,\"reviewId\":\"$admit\"}"
    test "$(db "select dockercontainerid from containers where verified_stack_owner(containers)='$stack'")" = "$id"
    test "$(db "select confirmedreleaseid is null from hoststacklinks where stackid='$stack'")" = t
    request 200 GET "stacks/$stack"
    request 204 POST "stacks/$stack/unmanage" -d "$(jq -c --arg p "$proj" '{rowVersion,projectName:$p}' /run/body)"
    test "$observed" = "$(docker inspect --format '{{.Id}} {{.State.StartedAt}}' "$service")"
    finish=$(docker create --network none citadel-host-test:1 /bin/busybox true)
    sleep 1
    docker events --since "$start" --until "$(date +%s)" --filter type=container --format '{{json .}}' >/run/events
    jq -se --arg p "$proj" --arg a "$guard" --arg b "$finish" '
        any(.[]; .Actor.ID==$a and .Action=="create") and
        any(.[]; .Actor.ID==$b and .Action=="create") and
        all(.[]; .Actor.Attributes["com.docker.compose.project"]!=$p)' /run/events >/dev/null
    docker rm "$guard" "$finish" >/dev/null
    echo 'Stale vacancy review, zero dispatch and pre-deployment removal passed'
    # Native compose run creates a one-off carrying the same service labels.
    # Its ID must stay outside the approved regular set on reimport.
    env -i HOME=/root PATH="$PATH" DOCKER_HOST="$DOCKER_HOST" COMPOSE_DISABLE_ENV_FILE=1 \
        docker compose --progress quiet -p "$proj" -f compose.yaml run --no-deps -d --name vacancy-once web >/dev/null
    once=$(docker inspect -f '{{.Id}}' vacancy-once)
    wait_for "select count(*) from containers where dockercontainerid='$once'" 1
    route=platforms/$platform/unmanaged-compose-projects/$proj
    body=$(jq -cn --argjson s "$selection" '{name:$s.projectName,stackSource:"Host",spec:$s,importKind:"ComposeProject"}')
    post "$route/import-draft" "$body"
    jq -e 'any(.issues[]; .code=="HostExcluded")' /run/body >/dev/null
    fingerprint=$(jq -er .previewFingerprint /run/body)
    post "$route/import" "$(jq -cn --argjson s "$body" --arg f "$fingerprint" '$s+{previewFingerprint:$f,importSensitiveEnvironmentAsSecrets:false,tagIds:[]}')"
    stack=$(jq -er .id /run/body)
    test "$(db "select dockercontainerid from containers where verified_stack_owner(containers)='$stack'")" = "$id"
    test "$(db "select stackid is null from containers where dockercontainerid='$once'")" = t
    request 204 POST "stacks/$stack/unmanage" -d "$(jq -c --arg p "$proj" '{rowVersion,projectName:$p}' /run/body)"
    test "$observed" = "$(docker inspect --format '{{.Id}} {{.State.StartedAt}}' "$service")"
    test "$(docker inspect -f '{{.State.Running}}' vacancy-once)" = true
    echo 'CLI-first Strict review and one-off exclusion on reimport passed'
)
vacancy_race

# Keep the real .env present in both cases. The CLI and prepared invocation
# must agree when a profile is selected and when implicit dotenv is disabled.
profile_modes() (
    set -eu
    umask 022
    mode=$1
    proj=profile_$mode
    mkdir "/srv/compose/$proj"
    cd "/srv/compose/$proj"
    printf 'FROM_BASE=project\n' >.env
    cat >compose.yaml <<'YAML'
services:
  web:
    image: citadel-host-test:1
    pull_policy: never
    network_mode: none
    command: ["/bin/busybox","sleep","900"]
    environment: {SOURCE: "${FROM_BASE:-isolated}"}
  extra:
    image: citadel-host-test:1
    pull_policy: never
    network_mode: none
    command: ["/bin/busybox","sleep","900"]
    profiles: [extras]
YAML
    case "$mode" in
        default)
            set -- --profile extras
            enabled='["extras"]'
            expected=project
            count=2
            env_mode=Default
            disable=0 ;;
        none)
            set --
            enabled='[]'
            expected=isolated
            count=1
            env_mode=None
            disable=1 ;;
        *) exit 1 ;;
    esac
    original() {
        env -i HOME=/root PATH="$PATH" DOCKER_HOST="$DOCKER_HOST" COMPOSE_DISABLE_ENV_FILE="$disable" \
            docker compose --progress quiet -p "$proj" -f compose.yaml "$@"
    }
    original "$@" config --format json >/run/profile-model
    jq -e --arg value "$expected" --argjson count "$count" \
        '(.services|length)==$count and .services.web.environment.SOURCE==$value' /run/profile-model >/dev/null
    selection=$(jq -cn --arg p "$proj" --arg mode "$env_mode" --argjson enabled "$enabled" \
        '{"$type":"Host",projectName:$p,rootId:"apps",projectDirectory:$p,composePaths:["compose.yaml"],envMode:$mode,profiles:$enabled}')
    request 409 POST "$projects" -d "$(jq -cn --argjson s "$selection" '{rootId:"apps",selection:($s|.profiles=["undeclared"])}')"
    post "$projects" "$(jq -cn --argjson s "$selection" '{rootId:"apps",selection:$s}')"
    link=$(jq -er .linkReviewId /run/body)
    post stacks "$(jq -cn --argjson s "$selection" --arg l "$link" --arg p "$platform" \
        '{name:$s.projectName,stackSource:"Host",spec:$s,hostReviewId:$l,platformId:$p}')"
    stack=$(jq -er .id /run/body)
    src=stacks/$stack/host-source
    consent Deployment
    deploy
    test "$(docker exec "$proj-web-1" /bin/busybox env | grep '^SOURCE=')" = "SOURCE=$expected"
    ids() { docker ps -q --no-trunc --filter label=com.docker.compose.project="$proj" | sort; }
    ids >/run/profile-ids
    test "$(wc -l </run/profile-ids)" = "$count"
    original "$@" up -d --no-build
    ids >/run/profile-after
    cmp /run/profile-ids /run/profile-after
    request 200 GET "stacks/$stack"
    request 204 POST "stacks/$stack/unmanage" -d "$(jq -c --arg p "$proj" '{rowVersion,projectName:$p}' /run/body)"
    echo "CLI profile and environment $mode parity with unchanged IDs passed"
)
profile_modes default
profile_modes none

# Automatic consent is independent of manual deployment approval. Use
# native operations for turnover and an exact SQL/Engine comparison for access.
automatic_limits() (
    set -eu
    umask 022
    proj=limits_test
    mkdir "/srv/compose/$proj"
    cd "/srv/compose/$proj"
    printf 'REV=unrelated\n' >.env
    cat >compose.yaml <<'YAML'
services:
  web:
    image: citadel-host-test:1
    pull_policy: never
    command: ["/bin/busybox","sleep","900"]
    stop_grace_period: 1s
    environment: { REV: one }
  worker:
    image: citadel-host-test:1
    pull_policy: never
    command: ["/bin/busybox","sleep","900"]
    stop_grace_period: 1s
    volumes: [state:/state]
volumes:
  state: {}
YAML
    local_cli() { env -i HOME=/root PATH="$PATH" DOCKER_HOST="$DOCKER_HOST" COMPOSE_DISABLE_ENV_FILE=1 docker compose --progress quiet -p "$proj" -f compose.yaml "$@"; }
    local_cli up -d --no-build
    wait_for "select count(*) from containers where stack='$proj'" 2
    selection=$(jq -cn --arg p "$proj" '{"$type":"Host",projectName:$p,rootId:"apps",projectDirectory:$p,composePaths:["compose.yaml"],envMode:"None"}')
    route=platforms/$platform/unmanaged-compose-projects/$proj
    body=$(jq -cn --argjson s "$selection" '{name:$s.projectName,stackSource:"Host",spec:$s,importKind:"ComposeProject"}')
    # A Strict review cannot be promoted to Automatic at confirmation.
    post "$route/import-draft" "$body"
    fingerprint=$(jq -er .previewFingerprint /run/body)
    auto_request() { jq -cn --argjson s "$body" --arg f "$fingerprint" '$s+{previewFingerprint:$f,importSensitiveEnvironmentAsSecrets:false,tagIds:[],acknowledgeAutomaticHostMembership:true}'; }
    request 409 POST "$route/import" -d "$(auto_request)"
    post "$route/import-draft" "$(echo "$body" | jq -Mc '.automaticHostMembership=true')"
    fingerprint=$(jq -er .previewFingerprint /run/body)
    jq -e 'any(.issues[]; .code=="HostAutomatic")' /run/body >/dev/null
    request 409 POST "$route/import" -d "$(auto_request | jq -Mc 'del(.acknowledgeAutomaticHostMembership)')"
    post "$route/import" "$(auto_request)"
    stack=$(jq -er .id /run/body)
    src=stacks/$stack/host-source
    generation=$(db "select generation from hoststacklinks where stackid='$stack'")
    request 200 GET "$src/ownership"
    grant=$(jq -er .automatic /run/body)
    test "$(db "select count(*) from hoststackdecisions where generation='$generation' and not pendingactivation and revokedat is null and kind='Automatic'")" = 1
    request 409 POST "$src/review" -d "{\"operationId\":\"$(uuid)\"}"
    test "$(db "select confirmedreleaseid is null from hoststacklinks where stackid='$stack'")" = t
    old_worker=$(docker inspect -f '{{.Id}}' limits_test-worker-1)
    old_web=$(docker inspect -f '{{.Id}}' limits_test-web-1)
    local_cli up -d --no-build --force-recreate
    for service in web worker; do
        current=$(docker inspect -f '{{.Id}}' "limits_test-$service-1")
        test "$current" != "$old_worker" && test "$current" != "$old_web"
        wait_for "select count(*) from containers where verified_stack_owner(containers)='$stack' and dockercontainerid='$current'" 1
    done
    echo 'All services replaced on the same network passed'
    local_cli up -d --no-build --force-recreate web
    new_id=$(docker inspect -f '{{.Id}}' limits_test-web-1)
    wait_for "select count(*) from containers where verified_stack_owner(containers)='$stack' and dockercontainerid='$new_id'" 1
    request 204 DELETE "$src/ownership/grant" -d "{\"decisionId\":\"$grant\"}"
    test "$(db "select count(*) from containers where verified_stack_owner(containers)='$stack' and dockercontainerid='$new_id'")" = 0
    request 200 PUT "$src/ownership" -d '{"action":"Admit","acknowledge":false}'
    review=$(jq -er .reviewId /run/body)
    request 200 PUT "$src/ownership" -d "{\"action\":\"Admit\",\"acknowledge\":true,\"reviewId\":\"$review\"}"
    echo 'Automatic import, exact-consent vetoes, CLI replacement and revocation passed'
    approved="select count(*) from containers where verified_stack_owner(containers)='$stack'"
    active="select count(*) from hoststackmembers where generation='$generation' and not suspended and retiredat is null"
    pending="select count(*) from hoststackholds where generation='$generation' and reason='Candidate'"
    rule='{"action":"Automatic","acknowledge":false,"maxReplicasPerService":2,"allowDefaultNetworkReplacement":true,"allowedLiteral":{"service":"web","name":"REV","value":"two"}}'
    request 200 PUT "$src/ownership" -d "$rule"
    expired=$(jq -er .reviewId /run/body)
    db "update hoststackreviews set issuedat=now()-interval '5 minutes', expiresat=now()-interval '1 second' where id='$expired'" >/dev/null
    request 409 PUT "$src/ownership" -d "$(echo "$rule" | jq -Mc --arg id "$expired" '.acknowledge=true|.reviewId=$id')"
    request 409 PUT "$src/ownership" -d "$(echo "$rule" | jq -Mc --arg id "$(uuid)" '.acknowledge=true|.reviewId=$id')"
    test "$(db "select count(*) from hoststackdecisions where generation='$generation' and revokedat is null")" = 0
    request 200 PUT "$src/ownership" -d "$rule"
    review=$(jq -er .reviewId /run/body)
    confirm=$(echo "$rule" | jq -Mc --arg id "$review" '.acknowledge=true|.reviewId=$id')
    request 409 PUT "$src/ownership" -d "$(echo "$confirm" | jq -Mc '.maxReplicasPerService=3')"
    request 200 PUT "$src/ownership" -d "$confirm"
    request 409 PUT "$src/ownership" -d "$confirm"
    request 200 GET "$src/ownership"
    current=$(jq -er .automatic /run/body)
    test "$current" != "$grant"
    request 204 DELETE "$src/ownership/grant" -d "{\"decisionId\":\"$grant\"}"
    request 200 GET "$src/ownership"
    test "$current" = "$(jq -er .automatic /run/body)"
    echo 'Repeated revocation of the previous grant left the new limits intact passed'
    request 409 POST "$src/review" -d "{\"operationId\":\"$(uuid)\"}"
    local_cli up -d --no-build --scale web=2
    wait_for "$approved" 3
    test "$(db "$active")" = 3
    echo 'Approved replica 1 to 2 passed'
    local_cli up -d --no-build --scale web=1
    wait_for "$active" 2
    sed -i 's/REV: one/REV: two/' compose.yaml
    local_cli up -d --no-build
    new_id=$(docker inspect -f '{{.Id}}' limits_test-web-1)
    wait_for "$approved and dockercontainerid='$new_id'" 1
    echo 'Approved alternate literal and scale back to 1 passed'
    sed -i 's/REV: two/REV: denied/' compose.yaml
    local_cli up -d --no-build --scale web=3
    wait_for "$pending" 3
    test "$(db "$approved")" = 1
    sed -i 's/REV: denied/REV: one/' compose.yaml
    local_cli up -d --no-build --scale web=1
    new_id=$(docker inspect -f '{{.Id}}' limits_test-web-1)
    wait_for "$approved and dockercontainerid='$new_id'" 1
    echo 'Mixed unapproved batch stayed out and original limits survived'
    # Keep the same tag and commands. An unreviewed Engine image must
    # not inherit access even if every Compose label matches.
    prior_image=$(docker image inspect -f '{{.Id}}' citadel-host-test:1)
    tar cf - -C /run/image . | docker import --change 'LABEL test.variant=two' - citadel-host-test:1 >/dev/null
    test "$(docker image inspect -f '{{.Id}}' citadel-host-test:1)" != "$prior_image"
    local_cli up -d --no-build --force-recreate --no-deps web
    new_id=$(docker inspect -f '{{.Id}}' limits_test-web-1)
    wait_for "$pending and containerid='$new_id'" 1
    test "$(db "$approved")" = 1
    docker tag host-source:fixture citadel-host-test:1
    test "$(docker image inspect -f '{{.Id}}' citadel-host-test:1)" = "$prior_image"
    local_cli up -d --no-build --force-recreate --no-deps web
    new_id=$(docker inspect -f '{{.Id}}' limits_test-web-1)
    wait_for "$approved and dockercontainerid='$new_id'" 1
    echo 'Same tag with a different image denied and verified image readmitted passed'
    cp compose.yaml /run/limits-original
    sed -i '/^services:/a\  another:\n    image: citadel-host-test:1\n    pull_policy: never\n    command: ["/bin/busybox","sleep","900"]\n    stop_grace_period: 1s' compose.yaml
    local_cli up -d --no-build --force-recreate web another
    wait_for "$pending" 2
    test "$(db "$approved")" = 1
    local_cli rm --stop --force another
    cp /run/limits-original compose.yaml
    local_cli up -d --no-build --force-recreate --no-deps web
    new_id=$(docker inspect -f '{{.Id}}' limits_test-web-1)
    wait_for "$approved and dockercontainerid='$new_id'" 1
    echo 'New service held the full batch with no expansion of limits passed'
    docker exec limits_test-worker-1 /bin/busybox touch /state/retained
    old_network=$(docker network inspect limits_test_default -f '{{.Id}}')
    local_cli down
    wait_for "$active" 0
    wait_for "select lastempty is not null from hoststacklinks where generation='$generation'" t
    local_cli up -d --no-build
    test "$(docker network inspect limits_test_default -f '{{.Id}}')" != "$old_network"
    docker exec limits_test-worker-1 /bin/busybox test -f /state/retained
    wait_for "$approved" 2
    request 409 POST "$src/review" -d "{\"operationId\":\"$(uuid)\"}"
    echo 'Observed shutdown, named volume continuity and approved new default network passed'

    preserve() {
        docker inspect --format '{{.Id}} {{.State.StartedAt}} {{.State.Status}}' limits_test-web-1 limits_test-worker-1
        docker network inspect limits_test_default -f '{{.Id}}'
        docker volume inspect limits_test_state -f '{{.CreatedAt}} {{.Mountpoint}}'
        sha256sum compose.yaml
    }
    preserve >/run/limits-before
    # Carry an unused review across a real disconnect. The daemon, files,
    # approval, human session and every container remain unchanged.
    case "$executor" in
        direct | edge)
            request 200 PUT "$src/deployment-authorization" -d '{"action":"Deployment","acknowledge":false}'
            stale=$(jq -er .reviewId /run/body)
            stop_guest_agent
            test "$(db "$approved")" = 0
            test "$(db "select count(*) from hoststackreviews where id='$stale'")" = 0
            launch_guest_agent
            wait_for "select status from platforms where id='$platform'" Online
            wait_for "$approved" 2
            request 409 PUT "$src/deployment-authorization" -d "{\"action\":\"Deployment\",\"acknowledge\":true,\"reviewId\":\"$stale\"}"
            echo 'Guest Agent reconnected and rejected pre-disconnect consent passed'
            ;;
    esac
    consent Deployment
    request 200 GET "$src/ownership"
    grant=$(jq -er .automatic /run/body)
    request 200 GET "$src/deployment-authorization"
    deployment=$(jq -er .deployment /run/body)
    case "$executor" in
        direct | edge) stop_guest_agent ;;
        native | packaged) mv compose.yaml unavailable ;;
    esac
    request 204 DELETE "$src/deployment-authorization" -d "{\"decisionId\":\"$deployment\"}"
    test "$(db "select count(*) from hoststackdecisions where decisionid='$grant' and revokedat is null")" = 1
    request 204 DELETE "$src/ownership/grant" -d "{\"decisionId\":\"$grant\"}"
    request 204 DELETE "$src/ownership/grant" -d "{\"decisionId\":\"$grant\"}"
    test "$(db "select count(*) from hoststackdecisions where generation='$generation' and revokedat is null")" = 0
    test "$(db "$approved")" = 0
    request 200 GET "stacks/$stack"
    version=$(jq -er .rowVersion /run/body)
    request 204 POST "stacks/$stack/unmanage" -d "{\"rowVersion\":$version,\"projectName\":\"$proj\"}"
    test "$(db "select count(*) from hoststacklinks where generation='$generation'")" = 0
    test "$(db "select count(*) from hoststackmembers where generation='$generation'")" = 0
    case "$executor" in
        direct | edge)
            launch_guest_agent
            wait_for "select status from platforms where id='$platform'" Online
            ;;
        native | packaged) mv unavailable compose.yaml ;;
    esac
    preserve >/run/limits-after
    cmp /run/limits-before /run/limits-after
    wait_for "select count(*) from containers where stack='$proj'" 2
    post "$route/import-draft" "$body"
    fingerprint=$(jq -er .previewFingerprint /run/body)
    post "$route/import" "$(auto_request | jq -Mc 'del(.acknowledgeAutomaticHostMembership)')"
    prior=$stack
    stack=$(jq -er .id /run/body)
    test "$stack" != "$prior"
    request 200 GET "stacks/$stack/host-source/ownership"
    jq -e '(.automatic or .deployment)|not' /run/body >/dev/null
    test "$(db "select count(*) from hoststacklinks where stackid='$stack' and generation<>'$generation' and confirmedreleaseid is null")" = 1
    preserve >/run/limits-after
    cmp /run/limits-before /run/limits-after
    echo 'Independent revocations, detach without source and fresh reimport passed'
)
automatic_limits
