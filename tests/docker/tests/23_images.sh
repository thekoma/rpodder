# Image cache — covers served from /api/2/images/{mac}?u=&w= on both backends
# (docs/specs/image-cache.md, "Verification criteria → Docker E2E").
#
# Requires mock-rss service in docker-compose (profile: test): /logo.png (800×800
# noise), /logo-broken (429), /feed/broken-logo, /feed/image-later.

MOCK_URL="${MOCK_URL:-http://host.docker.internal:8888}"
MOCK_FEED_HOST="${MOCK_FEED_HOST:-http://mock-rss:8888}"
# compose.e2e.yml sets RPODDER_BASE_URL to the address the tests use.
BASE_URL="${RPODDER_BASE_URL:-http://host.docker.internal:3005}"
STATIC_FEED="${MOCK_FEED_HOST}/feed/static"
BROKEN_FEED="${MOCK_FEED_HOST}/feed/broken-logo"
LATER_FEED="${MOCK_FEED_HOST}/feed/image-later"
DEVICE="e2e-covers"

if ! curl -sf "${MOCK_URL}/stats" >/dev/null 2>&1; then
  skip "image cache tests" "mock RSS server not running on ${MOCK_URL}"
  return 0
fi
curl -sf "${MOCK_URL}/reset" >/dev/null

enc() { echo -n "$1" | jq -sRr @uri; }
podcast_json() { http_body "${RPODDER_URL}/api/2/data/podcast.json?url=$(enc "$1")" -u "$AUTH_HEADER"; }
episodes_json() { http_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=$(enc "$1")" -u "$AUTH_HEADER"; }
mock_stat() { curl -sf "${MOCK_URL}/stats" | jq -r "$1"; }
has_cover() { [ -n "$(podcast_json "$1" | jq -r '.cover_url // empty')" ]; }
refresh() {
  local status
  status=$(http_post_status "${RPODDER_URL}/api/admin/feeds/update/single?url=$(enc "$1")" -u "$AUTH_HEADER")
  assert_status "images: refresh $(basename "$1")" "200" "$status"
}

http_post_body "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${DEVICE}.json" -u "$AUTH_HEADER" \
  -d "{\"add\":[\"${STATIC_FEED}\",\"${BROKEN_FEED}\",\"${LATER_FEED}\"],\"remove\":[]}" >/dev/null
refresh "$STATIC_FEED"
refresh "$BROKEN_FEED"
refresh "$LATER_FEED"

# --- A cover is fetched once, resized, and served from the store ---
wait_until "images: static podcast has a cover_url" has_cover "$STATIC_FEED"
podcast=$(podcast_json "$STATIC_FEED")
COVER=$(echo "$podcast" | jq -r '.cover_url')
assert_json "images: logo_url keeps the publisher's URL" "$podcast" '.logo_url' "${MOCK_FEED_HOST}/logo.png"
case "$COVER" in
  /api/2/images/*) pass "images: cover_url is a cached cover" ;;
  *) fail "images: cover_url is a cached cover" "$COVER" ;;
esac

large_type=$(curl -s -o /tmp/cover-600 -w '%{http_code} %{content_type}' "${RPODDER_URL}${COVER}")
assert_status "images: first GET serves the 600 px JPEG" "200 image/jpeg" "$large_type"
curl -s -o /tmp/cover-600b "${RPODDER_URL}${COVER}" >/dev/null
assert_status "images: a second GET does not fetch again" "1" "$(mock_stat '.logo')"
small_type=$(curl -s -o /tmp/cover-160 -w '%{http_code} %{content_type}' "${RPODDER_URL}${COVER}&w=160")
assert_status "images: w=160 serves a JPEG" "200 image/jpeg" "$small_type"
large_bytes=$(wc -c < /tmp/cover-600)
small_bytes=$(wc -c < /tmp/cover-160)
if [ "$small_bytes" -gt 0 ] && [ "$small_bytes" -lt "$large_bytes" ]; then
  pass "images: the 160 px file is smaller (${small_bytes} < ${large_bytes} bytes)"
else
  fail "images: the 160 px file is smaller" "${small_bytes} vs ${large_bytes} bytes"
fi

head=$(curl -s -I "${RPODDER_URL}${COVER}")
head_status=$(echo "$head" | head -1 | awk '{print $2}')
assert_status "images: HEAD answers 200" "200" "$head_status"
if echo "$head" | grep -qi '^content-type: image/jpeg'; then
  pass "images: HEAD carries image/jpeg"
else
  fail "images: HEAD carries image/jpeg" "$(echo "$head" | grep -i content-type)"
fi

# A mac changed by one character is refused without a fetch.
mac=$(echo "$COVER" | sed -E 's#^/api/2/images/([0-9a-f]+)\?.*#\1#')
last=${mac: -1}
other=$([ "$last" = "0" ] && echo 1 || echo 0)
forged="/api/2/images/${mac%?}${other}?${COVER#*\?}"
assert_status "images: a forged mac gives 404" "404" "$(http_status "${RPODDER_URL}${forged}")"
assert_status "images: a forged mac fetches nothing" "1" "$(mock_stat '.logo')"

# scaled_logo_url: the absolute 160 px cover for gpodder clients.
SCALED=$(echo "$podcast" | jq -r '.scaled_logo_url')
case "$SCALED" in
  "${BASE_URL}/api/2/images/"*"&w=160") pass "images: scaled_logo_url is absolute and 160 px" ;;
  *) fail "images: scaled_logo_url is absolute and 160 px" "$SCALED" ;;
esac
scaled_type=$(curl -s -o /dev/null -w '%{http_code} %{content_type}' "${RPODDER_URL}${SCALED#"$BASE_URL"}")
assert_status "images: scaled_logo_url serves a JPEG" "200 image/jpeg" "$scaled_type"

# The static feed's first item has its own <itunes:image>.
ep_cover=$(episodes_json "$STATIC_FEED" | jq -r '[.episodes[] | select(.cover_url != null)] | length')
if [ "${ep_cover:-0}" -ge 1 ]; then
  pass "images: the static feed's first episode has a cover_url"
else
  fail "images: the static feed's first episode has a cover_url" "$(episodes_json "$STATIC_FEED" | jq -c '[.episodes[] | {title, cover_url}]')"
fi

# --- A source the server cannot fetch redirects image loads to the original ---
wait_until "images: broken-logo podcast has a cover_url" has_cover "$BROKEN_FEED"
BROKEN=$(podcast_json "$BROKEN_FEED" | jq -r '.cover_url')
redirect=$(curl -s -o /dev/null -w '%{http_code} %{redirect_url}' -H 'Sec-Fetch-Dest: image' "${RPODDER_URL}${BROKEN}")
assert_status "images: a 429 source redirects an image load to it" "302 ${MOCK_FEED_HOST}/logo-broken" "$redirect"
assert_status "images: and gives 404 to anything else" "404" "$(http_status "${RPODDER_URL}${BROKEN}")"
curl -s -o /dev/null -H 'Sec-Fetch-Dest: image' "${RPODDER_URL}${BROKEN}"
assert_status "images: the failed source is not fetched again" "1" "$(mock_stat '.logo_broken')"

# --- An existing episode gains its cover when the feed adds one ---
later_cover() { episodes_json "$LATER_FEED" | jq -r '.episodes[0].cover_url // empty'; }
later_ready() { [ "$(episodes_json "$LATER_FEED" | jq '.episodes | length')" = "1" ]; }
wait_until "images: image-later episode indexed" later_ready
assert_status "images: the episode starts with no cover" "" "$(later_cover)"
curl -sf -X POST "${MOCK_URL}/image-later/on" >/dev/null
refresh "$LATER_FEED"
later_has_cover() { [ -n "$(later_cover)" ]; }
wait_until "images: the episode gains its cover after the feed changes" later_has_cover \
  && pass "images: the episode gains its cover after the feed changes"

# --- gpodder sync keeps the publisher's URL ---
updates=$(http_body "${RPODDER_URL}/api/2/updates/${RPODDER_USER}/${DEVICE}.json?since=0" -u "$AUTH_HEADER")
assert_json "images: updates add[] keeps logo_url" "$updates" \
  "[.add[] | select(.url == \"${STATIC_FEED}\")][0].logo_url" "${MOCK_FEED_HOST}/logo.png"

# --- Admin card and settings group ---
admin=$(http_body "${RPODDER_URL}/api/admin/images" -u "$AUTH_HEADER")
assert_json "images: admin card says on" "$admin" '.on' "true"
if [ "$(echo "$admin" | jq '.usage.images')" -ge 1 ] 2>/dev/null; then
  pass "images: admin card counts the stored covers"
else
  fail "images: admin card counts the stored covers" "$admin"
fi
settings=$(http_body "${RPODDER_URL}/api/admin/settings" -u "$AUTH_HEADER")
assert_json "images: settings expose max_mb" "$settings" '.images.max_mb.value' "512"
assert_json "images: settings expose retention_days" "$settings" '.images.retention_days.value' "90"
