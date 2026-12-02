# Player phase A: POST /api/2/me/skips (listening statistics) and the
# normalised-URL fallback of GET /api/2/data/episode.json.
#
# Requires the mock-rss service (profile: test).

MOCK_URL="${MOCK_URL:-http://host.docker.internal:8888}"
MOCK_FEED_HOST="${MOCK_FEED_HOST:-http://mock-rss:8888}"
SKIPS_DEVICE="e2e-skips"

if ! curl -sf "${MOCK_URL}/stats" >/dev/null 2>&1; then
  skip "skips tests" "mock RSS server not running on ${MOCK_URL}"
  return 0
fi

SKIPS_FEED="${MOCK_FEED_HOST}/feed/static"
skips_enc() { printf %s "$1" | jq -sRr @uri; }
SKIPS_ENC=$(skips_enc "$SKIPS_FEED")
SKIPS_JAR=$(mktemp)

# --- Subscribe, refresh, wait for the two episodes ---
http_post_body "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${SKIPS_DEVICE}.json" \
  -u "$AUTH_HEADER" -d "{\"add\":[\"${SKIPS_FEED}\"],\"remove\":[]}" >/dev/null
status=$(http_post_status "${RPODDER_URL}/api/admin/feeds/update/single?url=${SKIPS_ENC}" -u "$AUTH_HEADER")
assert_status "skips: refresh static feed" "200" "$status"

skips_episodes() {
  http_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=${SKIPS_ENC}" -u "$AUTH_HEADER"
}
skips_indexed() {
  [ "$(skips_episodes | jq '[.episodes[] | select(.url != null)] | length')" = "2" ]
}
WAIT_UNTIL_MAX=60 wait_until "skips: static feed episodes indexed" skips_indexed

EP_URL=$(skips_episodes | jq -r '[.episodes[] | select(.url != null)][0].url')
EP_TITLE=$(skips_episodes | jq -r '[.episodes[] | select(.url != null)][0].title')

# --- Cookie login ---
status=$(http_post_status "${RPODDER_URL}/api/2/auth/${RPODDER_USER}/login.json" \
  -u "$AUTH_HEADER" -c "$SKIPS_JAR")
assert_status "skips: cookie login" "200" "$status"

post_skips() { # episode-url body-skipped-json -> status (cookie auth)
  http_post_status "${RPODDER_URL}/api/2/me/skips" -b "$SKIPS_JAR" \
    -H 'Content-Type: application/json' \
    -d "{\"podcast\":\"${SKIPS_FEED}\",\"episode\":\"$1\",\"skipped\":$2}"
}

# --- Accepted reports (the second one upserts the same day's counters) ---
assert_status "skips: report accepted" "204" \
  "$(post_skips "$EP_URL" '[{"kind":"ad","seconds":15},{"kind":"intro","seconds":8}]')"
assert_status "skips: same day again accepted" "204" \
  "$(post_skips "$EP_URL" '[{"kind":"ad","seconds":20}]')"

# --- Rejected reports ---
assert_status "skips: kind unknown is rejected" "400" \
  "$(post_skips "$EP_URL" '[{"kind":"unknown","seconds":5}]')"
assert_status "skips: seconds 0 is rejected" "400" \
  "$(post_skips "$EP_URL" '[{"kind":"ad","seconds":0}]')"
assert_status "skips: unknown episode" "404" \
  "$(post_skips "${MOCK_FEED_HOST}/audio/no-such-episode.mp3" '[{"kind":"ad","seconds":5}]')"

status=$(http_post_status "${RPODDER_URL}/api/2/me/skips" \
  -H 'Content-Type: application/json' \
  -d "{\"podcast\":\"${SKIPS_FEED}\",\"episode\":\"${EP_URL}\",\"skipped\":[{\"kind\":\"ad\",\"seconds\":5}]}")
assert_status "skips: requires auth" "401" "$status"

# --- episode.json falls back to the normalised URLs (trailing slash) ---
exact=$(http_body "${RPODDER_URL}/api/2/data/episode.json?podcast=$(skips_enc "$SKIPS_FEED")&url=$(skips_enc "$EP_URL")")
assert_json "episode.json: exact URLs find the episode" "$exact" '.title' "$EP_TITLE"
fallback=$(http_body "${RPODDER_URL}/api/2/data/episode.json?podcast=$(skips_enc "${SKIPS_FEED}/")&url=$(skips_enc "${EP_URL}/")")
assert_json "episode.json: URLs with a trailing slash find the same episode" "$fallback" '.title' "$EP_TITLE"

rm -f "$SKIPS_JAR"
