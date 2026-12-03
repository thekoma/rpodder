# Podcast page cuts (docs/specs/player-phase-b.md): episodes.json gives a
# subscribed caller with a session the podcast's cut totals and each
# episode's cut map; Basic Auth alone (public directory) gets neither.
#
# Runs after 12_segments.sh, which leaves jingle-dai analysed, ep1 with stored
# segments (intro, the 60-80 s ad, outro), and $RPODDER_USER subscribed (device
# e2e-seg); 16 only reads it, 13-17 change nothing on it. Not jingle-a (12 purges
# it) nor jingle-b (its one episode may keep no stored segment). Same skips as 12.

MOCK_URL="${MOCK_URL:-http://host.docker.internal:8888}"
MOCK_FEED_HOST="${MOCK_FEED_HOST:-http://mock-rss:8888}"

if ! curl -sf "${MOCK_URL}/stats" >/dev/null 2>&1; then
  skip "podcast cuts tests" "mock RSS server not running on ${MOCK_URL}"
  return 0
fi

status=$(http_status "${RPODDER_URL}/api/admin/analysis" -u "$AUTH_HEADER")
if [ "$status" != "200" ] || [ "$(http_body "${RPODDER_URL}/api/admin/analysis" -u "$AUTH_HEADER" | jq -r '.enabled')" != "true" ]; then
  skip "podcast cuts tests" "audio analysis not available or disabled (admin status ${status})"
  return 0
fi

CUTS_FEED="${MOCK_FEED_HOST}/feed/jingle-dai"
CUTS_ENC=$(printf %s "$CUTS_FEED" | jq -sRr @uri)
CUTS_JAR=$(mktemp)

status=$(http_post_status "${RPODDER_URL}/api/2/auth/${RPODDER_USER}/login.json" \
  -u "$AUTH_HEADER" -c "$CUTS_JAR")
assert_status "cuts: cookie login" "200" "$status"

cuts_page() { # cookie auth
  http_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=${CUTS_ENC}" -b "$CUTS_JAR"
}
cuts_ready() {
  [ "$(cuts_page | jq -r '((.cut_summary.analysed // 0) >= 1)')" = "true" ]
}
WAIT_UNTIL_MAX=60 wait_until "cuts: jingle-dai has an analysed episode" cuts_ready

# --- 1. The summary ---
page=$(cuts_page)
assert_json "cuts: the summary names the podcast" "$page" \
  '(.cut_summary.podcast_id | type == "string" and length > 0)' "true"
assert_json "cuts: analysed episodes are among the episodes" "$page" \
  '.cut_summary.episodes >= .cut_summary.analysed' "true"
assert_json "cuts: ad time, intros and outros are numbers >= 0" "$page" \
  '[.cut_summary.ad_ms, .cut_summary.intros, .cut_summary.outros] | all(type == "number" and . >= 0)' "true"

# --- 2. The map of ep1 holds every stored segment of /me/segments ---
# Copy-only ads are built at read time (reportable false) and never stored.
EP1=$(printf %s "$page" | jq -r '.episodes[] | select(.title == "Jingle DAI ep1") | .url')
map_len=$(printf %s "$page" | jq '[.episodes[] | select(.title == "Jingle DAI ep1") | (.cut_map.cuts // [])[]] | length')
segs=$(http_body "${RPODDER_URL}/api/2/me/segments?podcast=${CUTS_ENC}&episode=$(printf %s "$EP1" | jq -sRr @uri)" \
  -u "$AUTH_HEADER")
seg_len=$(printf %s "$segs" | jq '[.segments[] | select(.reportable != false)] | length')
assert_json "cuts: ep1 has a cut map" "$map_len" '. >= 1' "true"
assert_json "cuts: ep1 map has every stored segment ($seg_len)" "$map_len" ". == ${seg_len:-0}" "true"
assert_json "cuts: /me/segments names the same podcast" "$segs" '.podcast_id' \
  "$(printf %s "$page" | jq -r '.cut_summary.podcast_id')"

# --- 3. Basic Auth on the public directory: no cut fields ---
basic=$(http_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=${CUTS_ENC}" -u "$AUTH_HEADER")
assert_json "cuts: Basic Auth gets no summary" "$basic" 'has("cut_summary")' "false"
assert_json "cuts: Basic Auth gets no cut maps" "$basic" 'any(.episodes[]; has("cut_map"))' "false"

rm -f "$CUTS_JAR"
