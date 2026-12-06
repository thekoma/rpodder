# Provider plugins that fetch their own audio: the shell plugin
# tests/docker/fake-media-provider.sh, which compose.e2e.yml bind-mounts into
# the providers directory. A page address pasted in Add feed becomes a shared
# provider podcast (POST /api/2/me/providers/resolve); its episode has no
# public audio link, so the feed points at rpodder's media route, which
# downloads the file through the plugin into the episode cache and serves it.
# The cache switch stops the media route.
#
# Run through run-integration.sh, which passes compose.e2e.yml and sets
# RPODDER_CACHE_BACKEND=disk; without them the script skips (it fails instead
# when PROVIDERS_E2E=1, which run-integration.sh sets).

PM_ID="fake-media"
PM_PAGE="e2e1"
PM_DEVICE="e2e-media"
PM_USER_B="media_b"
PM_PASS_B="media-pass"
PM_B_AUTH="${PM_USER_B}:${PM_PASS_B}"
PM_SELECT=".providers[] | select(.id == \"${PM_ID}\")"
PM_PAYLOAD="RIFF fake media payload"

pm_resolve() {
  curl -s -X POST -H 'Content-Type: application/json' -u "$AUTH_HEADER" \
    -w '\n%{http_code}' -d "{\"url\":\"$1\"}" \
    "${RPODDER_URL}/api/2/me/providers/resolve" 2>/dev/null
}
pm_settings() {
  http_put_status "${RPODDER_URL}/api/admin/settings" -u "$AUTH_HEADER" -d "$1"
}

# --- 1. The plugin is loaded and the disk cache is on ---
admin_json=$(http_body "${RPODDER_URL}/api/admin/providers" -u "$AUTH_HEADER")
if [ -z "$(echo "$admin_json" | jq -c "$PM_SELECT" 2>/dev/null)" ]; then
  if [ "${PROVIDERS_E2E:-}" = "1" ]; then
    fail "provider media: plugin ${PM_ID} not loaded" "check the compose.e2e.yml mount"
  else
    skip "provider media tests" "plugin ${PM_ID} not loaded (run through run-integration.sh)"
  fi
  return 0
fi
cache_backend=$(http_body "${RPODDER_URL}/api/admin/cache" -u "$AUTH_HEADER" | jq -r '.backend')
if [ "$cache_backend" != "disk" ]; then
  skip "provider media tests" "disk cache not active (backend '${cache_backend}')"
  return 0
fi
assert_json "provider media: the plugin is listed" "$admin_json" "$PM_SELECT | .name" "Fake media (sh)"

status=$(http_put_status "${RPODDER_URL}/api/admin/providers/${PM_ID}" -u "$AUTH_HEADER" \
  -d '{"enabled":true,"access":"all","users":[],"config":{}}')
assert_status "provider media: enable the plugin for everyone" "200" "$status"

# --- 2. Resolve: a page of the plugin's site, another site, a page it refuses ---
resp=$(pm_resolve "https://fake.test/${PM_PAGE}")
status=${resp##*$'\n'}
body=${resp%$'\n'*}
assert_status "provider media: resolve a page of the plugin's site" "200" "$status"
assert_json "provider media: resolve names the plugin" "$body" '.provider' "Fake media (sh)"
CANON=$(echo "$body" | jq -r '.feed_url')
case "$CANON" in
  */feeds/${PM_ID}/${PM_PAGE}.xml) pass "provider media: resolve returns the canonical feed URL" ;;
  *) fail "provider media: resolve returns the canonical feed URL" "got '${CANON}'" ;;
esac

resp=$(pm_resolve "https://example.com/podcast.xml")
assert_status "provider media: another site is 404" "404" "${resp##*$'\n'}"
assert_json "provider media: another site says no_provider" "${resp%$'\n'*}" '.error' "no_provider"
resp=$(pm_resolve "https://fake.test/")
assert_status "provider media: a page the plugin refuses is 422" "422" "${resp##*$'\n'}"

# --- 3. Subscribe (as Add feed does); the feed points at the media route ---
status=$(http_post_status "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${PM_DEVICE}.json" \
  -u "$AUTH_HEADER" -d "{\"add\":[\"${CANON}\"],\"remove\":[]}")
assert_status "provider media: subscribe to the resolved podcast" "200" "$status"

pm_feed() {
  http_body "${RPODDER_URL}/api/2/me/providers" -u "$AUTH_HEADER" \
    | jq -r ".[] | select(.id == \"${PM_ID}\") | .followed[] | select(.url == \"${CANON}\") | .feed_url"
}
FEED=$(pm_feed)
pm_enclosure() {
  curl -s "$FEED" 2>/dev/null | grep -o "url=\"[^\"]*/feeds/${PM_ID}/${PM_PAGE}/media/[^\"]*\"" \
    | head -1 | sed 's/^url="//; s/"$//'
}
pm_has_enclosure() { [ -n "$(pm_enclosure)" ]; }
MEDIA=""
if [ -n "$FEED" ] && wait_until "provider media: the feed lists the episode" pm_has_enclosure; then
  MEDIA=$(pm_enclosure)
  pass "provider media: the feed lists the episode"
fi
if [ -z "$MEDIA" ]; then
  fail "provider media: the episode's media URL" "no enclosure in '${FEED}'"
  return 0
fi
case "$MEDIA" in
  *"?token="*) pass "provider media: the media URL carries the user's token" ;;
  *) fail "provider media: the media URL carries the user's token" "got '${MEDIA}'" ;;
esac
MEDIA_CANON=${MEDIA%%\?*}

# --- 4. The media route downloads through the plugin, then serves the file ---
assert_status "provider media: the media URL without a token is 401" "401" "$(http_status "$MEDIA_CANON")"
pm_ready() { [ "$(http_status "$MEDIA")" = "200" ]; }
if wait_until "provider media: the episode becomes playable" pm_ready; then
  pass "provider media: the episode becomes playable"
  got=$(curl -s "$MEDIA" 2>/dev/null)
  assert_json "provider media: the body is the plugin's file" "\"${got}\"" '.' "$PM_PAYLOAD"
  ctype=$(curl -s -o /dev/null -w '%{content_type}' "$MEDIA" 2>/dev/null)
  assert_json "provider media: the type is the plugin's" "\"${ctype}\"" '.' "audio/wav"
  assert_status "provider media: a range request is 206" "206" \
    "$(http_status -H 'Range: bytes=0-3' "$MEDIA")"
fi

# --- 5. Another user with access plays the cached file without following it ---
status=$(http_post_status "${RPODDER_URL}/api/admin/users" -u "$AUTH_HEADER" \
  -d "{\"username\":\"${PM_USER_B}\",\"password\":\"${PM_PASS_B}\"}")
if [ "$status" = "409" ]; then
  http_post_status "${RPODDER_URL}/api/admin/users/${PM_USER_B}/password" -u "$AUTH_HEADER" \
    -d "{\"password\":\"${PM_PASS_B}\"}" >/dev/null
  http_post_status "${RPODDER_URL}/api/admin/users/${PM_USER_B}/activate" -u "$AUTH_HEADER" >/dev/null
fi
token_b=$(http_post_body "${RPODDER_URL}/api/2/me/feed-token" -u "$PM_B_AUTH" | jq -r '.token')
if [ -n "$token_b" ] && [ "$token_b" != "null" ]; then
  assert_status "provider media: another user plays the cached episode" "200" \
    "$(http_status "${MEDIA_CANON}?token=${token_b}")"
else
  fail "provider media: another user plays the cached episode" "no feed token for ${PM_USER_B}"
fi

# --- 6. The cache switch: off stops the media route, on brings it back ---
assert_status "provider media: switch the cache off" "200" "$(pm_settings '{"cache":{"enabled":0}}')"
assert_status "provider media: the media route is 503 with the cache off" "503" "$(http_status "$MEDIA")"
assert_status "provider media: switch the cache back to its configuration" "200" \
  "$(pm_settings '{"cache":{"enabled":null}}')"
wait_until "provider media: playable again with the cache on" pm_ready \
  && pass "provider media: playable again with the cache on"
