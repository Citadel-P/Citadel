#!/usr/bin/env bash
# Run once per Local, Direct or Edge fixture. This script never deploys.
set -euo pipefail
set +x
umask 077
: "${CITADEL_TEST_API:?Disposable loopback Core URL including /api/v1}"
: "${CITADEL_TEST_TOKEN:?Disposable administrator token}"
: "${CITADEL_TEST_PLATFORM:?Disposable Platform UUID}"
: "${CITADEL_HOST_TEST_ROOT:?Empty writable Compose root shared with the executor at the same path}"
[[ $CITADEL_TEST_API =~ ^https?://127\.0\.0\.1:[0-9]+/api/v1$ ]]
[[ $CITADEL_TEST_PLATFORM =~ ^[0-9a-f-]{36}$ ]]
[[ $CITADEL_HOST_TEST_ROOT != / && $(realpath "$CITADEL_HOST_TEST_ROOT") == "$CITADEL_HOST_TEST_ROOT" ]]
[[ -d $CITADEL_HOST_TEST_ROOT && -z $(ls -A "$CITADEL_HOST_TEST_ROOT") ]]
work=$(mktemp -d)
project=$(mktemp -d "$CITADEL_HOST_TEST_ROOT/fixture-XXXXXXXX")
trap 'rm -rf -- "$work" "$project"' EXIT
printf 'Authorization: Bearer %s\n' "$CITADEL_TEST_TOKEN" >"$work/auth"
unset CITADEL_TEST_TOKEN
name=${project##*/}
name=${name,,}
route="platforms/$CITADEL_TEST_PLATFORM/host-stack-files"
body="$work/body"
api() {
  local status
  status=$(curl -q -sS --noproxy '*' --max-time 60 -H "@$work/auth" -H 'Content-Type: application/json' \
    "$CITADEL_TEST_API/$2" -X "$1" --data-binary @- -D "$work/headers" -o "$body" -w '%{http_code}' <<<"${3:-}")
  if [[ $status != "${4:-200}" ]]; then echo "Unexpected status $status on $1 $2" >&2; exit 1;fi
}
detach() {
  local version
  api GET "stacks/$stack"
  version=$(jq -er .rowVersion "$body")
  api POST "stacks/$stack/detach" "$(jq -cn --arg name "$name" --argjson version "$version" \
    '{confirmation:$name,rowVersion:$version}')" 204
}
status=$(curl -q -sS --noproxy '*' --max-time 10 -H 'Content-Type: application/json' \
  "$CITADEL_TEST_API/$route" -d '{"action":"Discover"}' -o /dev/null -w '%{http_code}')
[[ $status == 401 ]]
host=$(jq -cn --arg dir "$project" '{directory:$dir,composePaths:["compose.yaml"]}')
api POST "$route" "$(jq -cn --arg path "$project" '{action:"Inspect",path:$path}')"
jq -e '.newProject' "$body" >/dev/null
test -z "$(ls -A "$project")"
cat >"$work/compose.yaml" <<YAML
name: $name
services:
  web:
    image: alpine:3.24
    env_file: app.env
YAML
printf '# initial\r\nLEVEL=first\r\n' >"$work/original"
create=$(jq -cn --arg id "$CITADEL_TEST_PLATFORM" --argjson host "$host" --arg name "$name" \
  --rawfile yaml "$work/compose.yaml" --rawfile env "$work/original" \
  '{name:$name,platformId:$id,stackSource:"Host",spec:{"$type":"Host",host:$host,revision:"",projectName:$name},
    newHostFiles:[{path:"compose.yaml",content:$yaml},{path:".env",content:$env},{path:"app.env",content:"PRIVATE=fixture-one\n"}]}')
api POST stacks "$create"
stack=$(jq -er .id "$body")
cmp "$project/compose.yaml" "$work/compose.yaml"
cmp "$project/.env" "$work/original"
test "$(cat "$project/app.env")" = 'PRIVATE=fixture-one'
detach
mkdir "$project/data"
printf '    volumes: ["./data:/data"]\n' >>"$project/compose.yaml"
api POST stacks "$create" 409
grep -q 'volumes:' "$project/compose.yaml"
api POST "$route" '{"action":"Discover"}'
jq -e --arg path "$project/compose.yaml" '.projects | index($path) != null' "$body" >/dev/null
api POST "$route" "{\"action\":\"Preview\",\"host\":$host}"
jq -e --arg name "$name" '.project == $name and .problem==null and .services==["web"] and (.files|length)==3 and all(.files[]; .content==null)' "$body" >/dev/null
revision=$(jq -er .revision "$body")
api POST stacks "$(jq -cn --arg id "$CITADEL_TEST_PLATFORM" --arg revision "$revision" --argjson host "$host" --arg name "$name" \
  '{name:$name,platformId:$id,stackSource:"Host",spec:{"$type":"Host",host:$host,revision:$revision,projectName:$name}}')"
stack=$(jq -er .id "$body")
api GET "stacks/$stack"
if grep -q 'fixture-one' "$body";then echo 'Private content in ordinary Stack response' >&2;exit 1;fi
version=$(jq -er .rowVersion "$body")
api POST "$route" "{\"action\":\"Read\",\"stackId\":\"$stack\",\"path\":\"app.env\"}"
grep -iq '^cache-control: .*no-store' "$work/headers"
jq -e '.files[]|select(.path=="app.env")|.writable and .content=="PRIVATE=fixture-one\n"' "$body" >/dev/null
file_rev=$(jq -er '.files[]|select(.path=="app.env")|.revision' "$body")
save=$(jq -cn --arg id "$stack" --arg rev "$file_rev" --argjson version "$version" \
  '{action:"Save",stackId:$id,rowVersion:$version,edits:[{path:"app.env",revision:$rev,content:"PRIVATE=fixture-two\n"}]}')
api POST "$route" "$save"
test "$(cat "$project/app.env")" = 'PRIVATE=fixture-two'
test -z "$(find "$project" -name '.citadel-*' -print -quit)"
api POST "$route" "$save" 409
cmp "$project/.env" "$work/original"
detach
test "$(cat "$project/app.env")" = 'PRIVATE=fixture-two'
echo "Host creation, no-overwrite, discovery, link, private read, save, conflict and detach passed."
