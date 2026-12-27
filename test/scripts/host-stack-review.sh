#!/bin/sh
# Sourced only inside the networkless guest. No developer daemon, DB or files.
test "$PPID" = 1 && test -f /run/citadel-disposable-guest && test "$PGHOST" = /run/pg || exit 1
test "$DOCKER_HOST" = unix:///run/docker.sock && test "$(ls /sys/class/net)" = lo || exit 1

# Hold the permit or settlement transaction. A sequence lets the test
# release the transaction without contending for its row locks.
turnover_race() (
    set -eu
    policy=$1
    gate=$2
    expected=Unconfirmed
    if [ "$gate" = permit ]; then expected=Rejected; fi
    before=$(db "select confirmedreleaseid from hoststacklinks where stackid='$stack'")
    test -n "$before"
    old=$(member)
    sed -i "s/REV: .*/REV: r$(uuid)/" compose.yaml
    op=$(uuid)
    post "$src/review" "{\"operationId\":\"$op\"}"
    handle=$(jq -er .reviewId /run/body)
    payload=$(jq -cn --arg s "$stack" --arg h "$handle" --arg op "$op" '{id:$s,host:{operationId:$op,reviewId:$h,acknowledge:true}}')
    psql -v ON_ERROR_STOP=1 >/dev/null <<'SQL'
CREATE SEQUENCE guest_gate;
CREATE FUNCTION guest_watch() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF nextval('guest_gate')=1 THEN
        FOR i IN 1..450 LOOP
            IF (SELECT last_value FROM guest_gate)>1 THEN
                IF (SELECT last_value FROM guest_gate)=3 THEN
                    RAISE EXCEPTION 'transient settlement error' USING ERRCODE='40001';
                END IF;
                RETURN NEW;
            END IF;
            PERFORM pg_sleep(0.1);
        END LOOP;
        RAISE EXCEPTION 'test barrier timed out';
    END IF;
    RETURN NEW;
END $$;
SQL
    if [ "$gate" = permit ]; then
        db "create trigger guest_settlement before update of permitid on hoststackattempts for each row when (new.permitid is not null) execute function guest_watch()"
    else
        db "create trigger guest_settlement before update of decision on hoststackattempts for each row when (new.decision='Confirmed') execute function guest_watch()"
    fi
    post stacks/apply "$payload" &
    client=$!
    wait_for 'select is_called from guest_gate' t
    verified=$(member)
    if [ "$gate" = permit ]; then test "$old" = "$verified"; else test "$old" != "$verified"; fi
    native_up --force-recreate
    final=$(member)
    test "$verified" != "$final"
    if [ "$gate" = permit ]; then
        db "select setval('guest_gate',2)" >/dev/null
    else
        wait_for "select count(*) from containers where platformid='$platform' and dockercontainerid='$final'" 1
        wait_for "select count(*) from hoststackwatches where project='$proj' and '$final'=any(seen)" 1
        # A timed-out trigger or a retry must never count as a live sample.
        test "$(db "select count(*) from pg_stat_activity where datname=current_database() and wait_event='PgSleep' and query ilike '%hoststackattempts%'")" = 1
        test "$(db 'select last_value from guest_gate')" = 1
        db "select setval('guest_gate',$gate)" >/dev/null
    fi
    wait "$client"
    jq -e --arg expected "$expected" '.[-1].hostDecision==$expected' /run/body >/dev/null
    # A retry that reused an old Confirmed result would enter the trigger again.
    if [ "$gate" != permit ]; then test "$(db 'select last_value from guest_gate')" = "$gate"; fi
    db 'drop trigger guest_settlement on hoststackattempts; drop function guest_watch(); drop sequence guest_gate' >/dev/null
    post stacks/apply "$payload"
    jq -e --arg expected "$expected" '.[-1].hostDecision==$expected' /run/body >/dev/null
    test "$(db "select count(*) from hoststackattempts where operationkey='$op' and permitusedat is not null and decision='$expected'")" = 1
    if [ "$gate" = permit ]; then
        test "$(db "select commandoutcome is null and dispatchedat is null from hoststackattempts where operationkey='$op'")" = t
        echo 'Live replacement during permit delivery rejected before Compose dispatch passed'
    fi
    test "$(db "select confirmedreleaseid from hoststacklinks where stackid='$stack'")" = "$before"
    test "$final" = "$(member)"
    if [ "$gate" != permit ]; then echo "Settlement turnover kept the prior release $policy gate $gate passed"; fi
)

review_cases() (
    set -eu
    umask 022
    proj=bind_turnover
    mkdir -p "/srv/compose/$proj/data"
    cd "/srv/compose/$proj"
    tar cf - -C /run/image . | docker import --change 'CMD ["/bin/busybox","false"]' - entry-test:fixture >/dev/null
    original=$(docker image inspect -f '{{.Id}}' entry-test:fixture)
    docker tag "$original" entry-test:original
    cat >compose.yaml <<'YAML'
version: "3.8"
services:
  web:
    image: entry-test:fixture
    pull_policy: never
    entrypoint: ["/bin/busybox","sleep","900"]
    stop_grace_period: 1s
    volumes: ["./data:/data"]
    environment:
      REV: first
YAML
    native_up() { docker compose --progress quiet -p "$proj" -f compose.yaml up -d --no-build "$@"; }
    member() { docker inspect -f '{{.Id}}' bind_turnover-web-1; }
    wait_member() {
        wait_for "select count(*) from containers where dockercontainerid='$(member)' and stack='$proj'" 1
    }
    admit_current() {
        wait_member
        wait_for "select count(*) from hoststackholds where generation='$generation' and reason='Candidate' and containerid='$(member)'" 1
        request 200 PUT "$src/ownership" -d '{"action":"Admit","acknowledge":false}'
        review=$(jq -er .reviewId /run/body)
        request 200 PUT "$src/ownership" -d "{\"action\":\"Admit\",\"acknowledge\":true,\"reviewId\":\"$review\"}"
        wait_for "$approved" 1
    }
    native_up
    wait_member
    docker inspect bind_turnover-web-1 | jq -e '.[0].Config | (.Cmd|length)==0 and .Entrypoint==["/bin/busybox","sleep","900"]' >/dev/null
    selection=$(jq -cn --arg p "$proj" '{"$type":"Host",projectName:$p,rootId:"apps",projectDirectory:$p,composePaths:["compose.yaml"],envMode:"None"}')
    route=platforms/$platform/unmanaged-compose-projects/$proj
    body=$(jq -cn --argjson s "$selection" '{name:$s.projectName,stackSource:"Host",spec:$s,importKind:"ComposeProject"}')
    post "$route/import-draft" "$body"
    fingerprint=$(jq -er .previewFingerprint /run/body)
    post "$route/import" "$(jq -cn --argjson s "$body" --arg f "$fingerprint" '$s+{previewFingerprint:$f,importSensitiveEnvironmentAsSecrets:false,tagIds:[]}')"
    stack=$(jq -er .id /run/body)
    generation=$(db "select generation from hoststacklinks where stackid='$stack'")
    src=stacks/$stack/host-source
    approved="select count(*) from containers where verified_stack_owner(containers)='$stack'"
    consent Deployment
    initial=$(member)
    deploy
    native_up
    test "$(member)" = "$initial"
    release=$(db "select confirmedreleaseid from hoststacklinks where stackid='$stack'")
    hist=$(jq -cn --arg r "$release" '{action:"Admit",releaseId:$r,acknowledge:false}')
    request 200 PUT "$src/ownership" -d "$hist"
    sed -i 's/"900"/"899"/' compose.yaml
    native_up
    wait_member
    sed -i 's/"899"/"900"/' compose.yaml
    request 409 PUT "$src/ownership" -d "$hist"
    request 200 PUT "$src/ownership" -d '{"action":"Admit","acknowledge":false}'
    jq -e 'any(.effects[]; contains("container settings differ"))' /run/body >/dev/null
    tar cf - -C /run/image . | docker import --change 'LABEL test.variant=two' - entry-test:fixture >/dev/null
    native_up --force-recreate
    wait_member
    docker tag entry-test:original entry-test:fixture
    test "$(docker inspect -f '{{.Image}}' bind_turnover-web-1)" != "$original"
    request 409 PUT "$src/ownership" -d "$hist"
    native_up --force-recreate
    admit_current
    echo 'Historical command and running image mismatches refused passed'
    for gate in permit 2 3; do
        turnover_race Strict "$gate"
        admit_current
    done
    consent Automatic
    net=$(docker network inspect -f '{{.Id}}' bind_turnover_default)
    native_up --force-recreate
    wait_member
    wait_for "$approved and dockercontainerid='$(member)'" 1
    test "$(docker network inspect -f '{{.Id}}' bind_turnover_default)" = "$net"
    echo 'Bind-only single service entrypoint Apply and online Automatic turnover passed'
    for gate in 2 3; do
        turnover_race Automatic "$gate"
        # Changing REV was outside Automatic scope. Explicitly approve C.
        admit_current
    done
    docker compose --progress quiet -p "$proj" down
    wait_for "select lastempty is not null from hoststacklinks where generation='$generation'" t
    native_up
    wait_member
    wait_for "select count(*) from hoststackholds where generation='$generation' and reason='Candidate'" 1
    test "$(db "$approved")" = 0
    echo 'Bind-only observed empty interval requires review passed'
)
