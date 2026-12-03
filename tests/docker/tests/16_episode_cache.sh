# Shared episode cache (disk backend): an analysed episode is already cached,
# a second user gets the same entry without a new download, segments by cache
# entry, Range on the cached file, the admin cache numbers and the settings.
#
# Requires the mock-rss service (profile: test) and RPODDER_CACHE_BACKEND=disk
# (set by run-integration.sh). Uses /feed/jingle-dai, which 12_segments.sh also
# subscribes to; the second step works the same when this script runs alone.

MOCK_URL="${MOCK_URL:-http://host.docker.internal:8888}"
MOCK_FEED_HOST="${MOCK_FEED_HOST:-http://mock-rss:8888}"
CACHE_DEVICE="e2e-cache"
CACHE_USER2="e2e-cache2"
CACHE_PASS2="cache-pass"

if ! curl -sf "${MOCK_URL}/stats" >/dev/null 2>&1; then
  skip "episode cache tests" "mock RSS server not running on ${MOCK_URL}"
  return 0
fi
status=$(http_status "${RPODDER_URL}/api/admin/cache" -u "$AUTH_HEADER")
cache_backend=$(http_body "${RPODDER_URL}/api/admin/cache" -u "$AUTH_HEADER" | jq -r '.backend')
if [ "$status" != "200" ] || [ "$cache_backend" != "disk" ]; then
  skip "episode cache tests" "disk cache not active (admin status ${status}, backend '${cache_backend}')"
  return 0
fi

CACHE_FEED="${MOCK_FEED_HOST}/feed/jingle-dai"
cache_enc() { printf %s "$1" | jq -sRr @uri; }
CACHE_FEED_ENC=$(cache_enc "$CACHE_FEED")
CACHE_USER2_AUTH="${CACHE_USER2}:${CACHE_PASS2}"
cache_dai_media() { curl -sf "${MOCK_URL}/stats" | jq -r '.dai_media'; }

# --- 1. Subscribe, wait until ep1 is analysed and cached ---
http_post_body "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${CACHE_DEVICE}.json" \
  -u "$AUTH_HEADER" -d "{\"add\":[\"${CACHE_FEED}\"],\"remove\":[]}" >/dev/null
status=$(http_post_status "${RPODDER_URL}/api/admin/feeds/update/single?url=${CACHE_FEED_ENC}" -u "$AUTH_HEADER")
assert_status "cache: refresh jingle-dai" "200" "$status"

cache_episodes() { http_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=${CACHE_FEED_ENC}" -u "$AUTH_HEADER"; }
cache_indexed() { [ "$(cache_episodes | jq '[.episodes[] | select(.url != null)] | length')" = "3" ]; }
WAIT_UNTIL_MAX=60 wait_until "cache: jingle-dai indexed" cache_indexed
EP1=$(cache_episodes | jq -r '.episodes[] | select(.title == "Jingle DAI ep1") | .url')
EP1_ENC=$(cache_enc "$EP1")

cache_lookup() { # read-only lookup, never starts a download
  http_body "${RPODDER_URL}/api/2/me/cache?podcast=${CACHE_FEED_ENC}&episode=${EP1_ENC}" -u "$AUTH_HEADER"
}
ep1_cached() { [ "$(cache_lookup | jq -r '.state')" = "ready" ]; }
WAIT_UNTIL_MAX=300 wait_until "cache: ep1 analysed and cached" ep1_cached
FETCHES_BEFORE=$(cache_dai_media)

# --- 2. POST the entry: ready and identical, with no new fetch ---
cache_post() { # podcast episode [auth args...]
  local podcast="$1" episode="$2"; shift 2
  http_post_body "${RPODDER_URL}/api/2/me/cache" "$@" \
    -d "{\"podcast\":\"${podcast}\",\"episode\":\"${episode}\"}"
}
body=$(cache_post "$CACHE_FEED" "$EP1" -u "$AUTH_HEADER")
assert_json "cache: POST is ready" "$body" '.state' "ready"
assert_json "cache: POST match identical" "$body" '.match' "identical"
assert_json "cache: disk URL is same-origin audio" "$body" \
  '.url | startswith("/api/2/me/cache/") and endswith("/audio")' "true"
ENTRY_ID=$(echo "$body" | jq -r '.id')
ENTRY_URL=$(echo "$body" | jq -r '.url')
assert_json "cache: POST gives no publisher URL" "$body" 'tostring | contains("/cdn/dai/") | not' "true"
assert_json "cache: POST caused no new fetch" "$(( $(cache_dai_media) - FETCHES_BEFORE ))" '.' "0"

# GET by id, and the read-only lookup
body=$(http_body "${RPODDER_URL}/api/2/me/cache/${ENTRY_ID}" -u "$AUTH_HEADER")
assert_json "cache: GET by id is ready" "$body" '.state' "ready"
assert_json "cache: GET by id keeps the id" "$body" '.id' "$ENTRY_ID"
assert_json "cache: lookup returns the entry" "$(cache_lookup)" '.id' "$ENTRY_ID"
assert_status "cache: unknown id is 404" "404" \
  "$(http_status "${RPODDER_URL}/api/2/me/cache/00000000-0000-0000-0000-000000000000" -u "$AUTH_HEADER")"
assert_status "cache: malformed id is 404" "404" \
  "$(http_status "${RPODDER_URL}/api/2/me/cache/not-an-id" -u "$AUTH_HEADER")"
status=$(http_post_status "${RPODDER_URL}/api/2/me/cache" \
  -d "{\"podcast\":\"${CACHE_FEED}\",\"episode\":\"${EP1}\"}")
assert_status "cache: POST requires auth" "401" "$status"
status=$(http_post_status "${RPODDER_URL}/api/2/me/cache" -u "$AUTH_HEADER" \
  -d "{\"podcast\":\"${CACHE_FEED}\",\"episode\":\"${MOCK_FEED_HOST}/cdn/dai/99/a.wav\"}")
assert_status "cache: unknown episode is 404" "404" "$status"
status=$(http_post_status "${RPODDER_URL}/api/2/me/cache" -u "$AUTH_HEADER" -d 'not json')
assert_status "cache: bad body is 400" "400" "$status"

# --- 3. Segments by cache entry ---
body=$(http_body "${RPODDER_URL}/api/2/me/segments?podcast=${CACHE_FEED_ENC}&episode=${EP1_ENC}&cache=${ENTRY_ID}" -u "$AUTH_HEADER")
assert_json "cache: segments flag the entry as used" "$body" '.cache_entry' "true"
assert_json "cache: segments by entry are not empty" "$body" '(.segments | length) > 0' "true"
body=$(http_body "${RPODDER_URL}/api/2/me/segments?podcast=${CACHE_FEED_ENC}&episode=${EP1_ENC}&cache=00000000-0000-0000-0000-000000000000" -u "$AUTH_HEADER")
assert_json "cache: unknown entry id is ignored (no cache_entry)" "$body" 'has("cache_entry")' "false"

# --- 4. Range on the cached file, and its protection ---
status=$(http_status "${RPODDER_URL}${ENTRY_URL}" -u "$AUTH_HEADER" -H 'Range: bytes=0-99')
assert_status "cache: Range GET of the audio is 206" "206" "$status"
assert_json "cache: Range answer has the requested length" \
  "$(curl -s -o /dev/null -w '%{size_download}' -u "$AUTH_HEADER" -H 'Range: bytes=0-99' "${RPODDER_URL}${ENTRY_URL}")" '.' "100"
assert_status "cache: audio requires auth" "401" "$(http_status "${RPODDER_URL}${ENTRY_URL}")"
nosniff=$(curl -s -D - -o /dev/null -u "$AUTH_HEADER" -H 'Range: bytes=0-9' "${RPODDER_URL}${ENTRY_URL}" \
  | tr -d '\r' | grep -i '^x-content-type-options:' | tr 'A-Z' 'a-z' | awk '{print $2}')
if [ "$nosniff" = "nosniff" ]; then pass "cache: audio sends nosniff"
else fail "cache: audio sends nosniff" "header was '${nosniff}'"; fi

# --- 5. A second user gets the same entry, with no new fetch ---
status=$(http_post_status "${RPODDER_URL}/api/admin/users" -u "$AUTH_HEADER" \
  -d "{\"username\":\"${CACHE_USER2}\",\"password\":\"${CACHE_PASS2}\"}")
if [ "$status" = "409" ]; then
  http_post_status "${RPODDER_URL}/api/admin/users/${CACHE_USER2}/password" -u "$AUTH_HEADER" \
    -d "{\"password\":\"${CACHE_PASS2}\"}" >/dev/null
  http_post_status "${RPODDER_URL}/api/admin/users/${CACHE_USER2}/activate" -u "$AUTH_HEADER" >/dev/null
fi
http_post_body "${RPODDER_URL}/api/2/subscriptions/${CACHE_USER2}/${CACHE_DEVICE}.json" \
  -u "$CACHE_USER2_AUTH" -d "{\"add\":[\"${CACHE_FEED}\"],\"remove\":[]}" >/dev/null
body=$(cache_post "$CACHE_FEED" "$EP1" -u "$CACHE_USER2_AUTH")
assert_json "cache: second user POST is ready" "$body" '.state' "ready"
assert_json "cache: second user gets the same entry id" "$body" '.id' "$ENTRY_ID"
assert_json "cache: second user caused no new fetch" "$(( $(cache_dai_media) - FETCHES_BEFORE ))" '.' "0"
assert_status "cache: second user can read the audio" "206" \
  "$(http_status "${RPODDER_URL}${ENTRY_URL}" -u "$CACHE_USER2_AUTH" -H 'Range: bytes=0-99')"
assert_status "cache: non-admin cannot read admin cache numbers" "403" \
  "$(http_status "${RPODDER_URL}/api/admin/cache" -u "$CACHE_USER2_AUTH")"
assert_status "cache: non-admin cannot read admin settings" "403" \
  "$(http_status "${RPODDER_URL}/api/admin/settings" -u "$CACHE_USER2_AUTH")"

# --- 6. Admin cache numbers ---
# Earlier scripts analysed other episodes, which are cached too: check lower bounds.
body=$(http_body "${RPODDER_URL}/api/admin/cache" -u "$AUTH_HEADER")
assert_json "admin cache: backend disk" "$body" '.backend' "disk"
assert_json "admin cache: no problem" "$body" '.problem' "null"
assert_json "admin cache: at least one entry" "$body" '.entries >= 1' "true"
assert_json "admin cache: bytes cover an episode (2.4 MB WAV or more)" "$body" '.bytes >= 2400000' "true"
assert_json "admin cache: nothing preparing" "$body" '.preparing' "0"
assert_json "admin cache: free space is a number on disk" "$body" '(.free_bytes | type) == "number"' "true"
assert_json "admin cache: limits are listed" "$body" \
  '(.limits.retention_days | type) == "number" and (.limits.max_bytes | type) == "number" and (.limits.low_space_bytes | type) == "number"' "true"

# --- 7. Settings: PUT, GET, a bad value, back to the configuration ---
body=$(http_body "${RPODDER_URL}/api/admin/settings" -u "$AUTH_HEADER")
assert_json "settings: cache group is listed" "$body" '.cache.retention_days | has("value") and has("min") and has("max")' "true"
assert_json "settings: fixed shows the backend" "$body" '.fixed.cache_backend' "disk"

status=$(curl -s -o /dev/null -w '%{http_code}' -X PUT -H 'Content-Type: application/json' \
  -u "$AUTH_HEADER" "${RPODDER_URL}/api/admin/settings" -d '{"cache":{"retention_days":45}}')
assert_status "settings: PUT retention_days" "200" "$status"
body=$(http_body "${RPODDER_URL}/api/admin/settings" -u "$AUTH_HEADER")
assert_json "settings: GET shows the new value" "$body" '.cache.retention_days.value' "45"
assert_json "settings: GET shows it comes from the admin" "$body" '.cache.retention_days.source' "admin"
assert_json "admin cache: limits follow the setting" \
  "$(http_body "${RPODDER_URL}/api/admin/cache" -u "$AUTH_HEADER")" '.limits.retention_days' "45"

resp=$(curl -s -w '\n%{http_code}' -X PUT -H 'Content-Type: application/json' \
  -u "$AUTH_HEADER" "${RPODDER_URL}/api/admin/settings" -d '{"cache":{"max_gb":0}}')
assert_status "settings: max_gb 0 is rejected" "400" "$(echo "$resp" | tail -n1)"
assert_json "settings: the error names the field" "$(echo "$resp" | sed '$d')" '.field' "cache.max_gb"
assert_status "settings: unknown key is rejected" "400" \
  "$(curl -s -o /dev/null -w '%{http_code}' -X PUT -H 'Content-Type: application/json' -u "$AUTH_HEADER" \
     "${RPODDER_URL}/api/admin/settings" -d '{"cache":{"nonsense":1}}')"
assert_status "settings: bad body is rejected" "400" \
  "$(curl -s -o /dev/null -w '%{http_code}' -X PUT -H 'Content-Type: application/json' -u "$AUTH_HEADER" \
     "${RPODDER_URL}/api/admin/settings" -d 'not json')"
assert_json "settings: a rejected PUT changed nothing" \
  "$(http_body "${RPODDER_URL}/api/admin/settings" -u "$AUTH_HEADER")" '.cache.retention_days.value' "45"

# null removes the override: back to the configuration default
curl -s -o /dev/null -X PUT -H 'Content-Type: application/json' -u "$AUTH_HEADER" \
  "${RPODDER_URL}/api/admin/settings" -d '{"cache":{"retention_days":null}}'
assert_json "settings: null restores the configuration" \
  "$(http_body "${RPODDER_URL}/api/admin/settings" -u "$AUTH_HEADER")" '.cache.retention_days.source' "config"

curl -s -o /dev/null -X DELETE "${RPODDER_URL}/api/admin/users/${CACHE_USER2}" -u "$AUTH_HEADER"

# --- 8. The cache switch: off answers off and keeps the files, null turns it back on ---
# No `return` between the two PUTs: `fail` only counts, so the restore always runs and the
# scripts after this one find the cache on.
cache_switch() { # value
  curl -s -o /dev/null -w '%{http_code}' -X PUT -H 'Content-Type: application/json' \
    -u "$AUTH_HEADER" "${RPODDER_URL}/api/admin/settings" -d "{\"cache\":{\"enabled\":$1}}"
}
assert_status "switch: PUT enabled 0" "200" "$(cache_switch 0)"
assert_json "switch: /me says no episode cache" \
  "$(http_body "${RPODDER_URL}/api/2/me" -u "$AUTH_HEADER")" '.episode_cache' "false"
assert_json "switch: POST answers off" "$(cache_post "$CACHE_FEED" "$EP1" -u "$AUTH_HEADER")" '.state' "off"
assert_status "switch: the cached file is 404" "404" \
  "$(http_status "${RPODDER_URL}${ENTRY_URL}" -u "$AUTH_HEADER" -H 'Range: bytes=0-99')"
assert_json "switch: stored episodes stay until they expire" \
  "$(http_body "${RPODDER_URL}/api/admin/cache" -u "$AUTH_HEADER")" '.entries >= 1' "true"
assert_status "switch: PUT enabled null" "200" "$(cache_switch null)"
body=$(cache_post "$CACHE_FEED" "$EP1" -u "$AUTH_HEADER")
assert_json "switch: back on, POST is ready again" "$body" '.state' "ready"
assert_json "switch: back on, the same entry" "$body" '.id' "$ENTRY_ID"
