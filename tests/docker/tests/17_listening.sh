# Player phase D: GET /api/2/me/listening (listening stats on the History page).
# Other scripts upload actions and skips for the same user, so this one reads
# period=all before and checks the differences after.
#
# Requires the mock-rss service (profile: test).

MOCK_URL="${MOCK_URL:-http://host.docker.internal:8888}"
MOCK_FEED_HOST="${MOCK_FEED_HOST:-http://mock-rss:8888}"
LISTEN_DEVICE="e2e-listening"

if ! curl -sf "${MOCK_URL}/stats" >/dev/null 2>&1; then
  skip "listening tests" "mock RSS server not running on ${MOCK_URL}"
  return 0
fi

LISTEN_FEED="${MOCK_FEED_HOST}/feed/static"
LISTEN_ENC=$(printf %s "$LISTEN_FEED" | jq -sRr @uri)
LISTEN_JAR=$(mktemp)

# --- Subscribe, refresh, wait for the two episodes ---
http_post_body "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${LISTEN_DEVICE}.json" \
  -u "$AUTH_HEADER" -d "{\"add\":[\"${LISTEN_FEED}\"],\"remove\":[]}" >/dev/null
status=$(http_post_status "${RPODDER_URL}/api/admin/feeds/update/single?url=${LISTEN_ENC}" -u "$AUTH_HEADER")
assert_status "listening: refresh static feed" "200" "$status"

listen_episodes() {
  http_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=${LISTEN_ENC}" -u "$AUTH_HEADER"
}
listen_indexed() {
  [ "$(listen_episodes | jq '[.episodes[] | select(.url != null)] | length')" = "2" ]
}
WAIT_UNTIL_MAX=60 wait_until "listening: static feed episodes indexed" listen_indexed

# The second episode: 15_skips.sh uses the first.
LISTEN_EP=$(listen_episodes | jq -r '[.episodes[] | select(.url != null)][1].url')

status=$(http_post_status "${RPODDER_URL}/api/2/auth/${RPODDER_USER}/login.json" \
  -u "$AUTH_HEADER" -c "$LISTEN_JAR")
assert_status "listening: cookie login" "200" "$status"

listening() { # period -> body (cookie auth)
  http_body "${RPODDER_URL}/api/2/me/listening?period=$1" -b "$LISTEN_JAR"
}

before=$(listening all)
assert_json "listening: all time answers with no from day" "$before" '.from' "null"

# --- 90 s of ads skipped in the browser ---
status=$(http_post_status "${RPODDER_URL}/api/2/me/skips" -b "$LISTEN_JAR" \
  -d "{\"podcast\":\"${LISTEN_FEED}\",\"episode\":\"${LISTEN_EP}\",\"skipped\":[{\"kind\":\"ad\",\"seconds\":90}]}")
assert_status "listening: skip report accepted" "204" "$status"

# --- Plays: read T after the report, so the web stretch's day is never before the first skip day ---
T=$(date +%s)
listen_play() { # device started position timestamp
  echo "{\"podcast\":\"${LISTEN_FEED}\",\"episode\":\"${LISTEN_EP}\",\"device\":\"$1\",\"action\":\"play\",\"started\":$2,\"position\":$3,\"total\":1800,\"timestamp\":$4}"
}
actions="[$(listen_play "$LISTEN_DEVICE" 0 100 "$T"),$(listen_play "$LISTEN_DEVICE" 0 400 $((T + 1))),$(listen_play "$LISTEN_DEVICE" 500 1500 $((T - 400 * 86400))),$(listen_play rpodder-web 1000 1300 $((T + 2)))]"
status=$(http_post_status "${RPODDER_URL}/api/2/episodes/${RPODDER_USER}.json" -u "$AUTH_HEADER" -d "$actions")
assert_status "listening: play actions uploaded" "200" "$status"

after=$(listening all)
delta() { # jq path -> after minus before
  echo $(( $(echo "$after" | jq "$1") - $(echo "$before" | jq "$1") ))
}
listen_expect() { # label expected actual
  if [ "$3" = "$2" ]; then pass "$1"; else fail "$1" "expected $2, got $3"; fi
}
# Stretches at started 0, 500 and 1000 count 400, 1000 and 300 seconds.
listen_expect "listening: audio seconds grow by the three stretches" "1700" "$(delta '.totals.listened_seconds')"
listen_expect "listening: browser seconds grow by the web stretch" "300" "$(delta '.totals.browser_seconds')"
listen_expect "listening: ad seconds grow by the report" "90" "$(delta '.totals.ad_seconds')"
assert_json "listening: skips are counted since a day" "$after" '.skips_since | type' "string"
assert_json "listening: no feed or episode URL in the response" "$after" \
  '[.. | strings | select(test("^https?://"))] | length' "0"

rm -f "$LISTEN_JAR"
