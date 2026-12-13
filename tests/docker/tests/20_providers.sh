# Provider plugins: the shell plugin tests/docker/fake-provider.sh, which
# compose.e2e.yml bind-mounts into the providers directory with
# RPODDER_BASE_URL set to the origin this container uses. Enabling it syncs
# two podcasts, adopts a stub uploaded before under a private feed URL, and
# serves tokened feeds; subscriptions return the user's link, or the canonical
# URL with X-Rpodder-Canonical-Feeds; the feed updater skips its own feeds.
#
# Run through run-integration.sh, which passes compose.e2e.yml; without it the
# plugin is not loaded and the script skips (it fails instead when PROVIDERS_E2E=1,
# which run-integration.sh sets). The plugin's media are the mock's
# tone WAV at http://mock-rss:8888 (fixed in the plugin).

PROV_ID="fake-sh"
PROV_MEDIA_HOST="http://mock-rss:8888"
PROV_DEVICE="e2e"
PROV_USER_B="provider_b"
PROV_PASS_B="provider-pass"
PROV_B_AUTH="${PROV_USER_B}:${PROV_PASS_B}"
PROV_SELECT=".providers[] | select(.id == \"${PROV_ID}\")"
PROV_PRIVATE_FEED="${PROV_MEDIA_HOST}/feed/private-e2e?token=e2e"
PROV_STUB_EPISODE="${PROV_MEDIA_HOST}/media/tone-s1-e1.wav"

prov_admin() { http_body "${RPODDER_URL}/api/admin/providers" -u "$AUTH_HEADER"; }
prov_enc() { printf %s "$1" | jq -sRr @uri; }

# --- 1. The plugin is loaded, not enabled ---
status=$(http_status "${RPODDER_URL}/api/admin/providers" -u "$AUTH_HEADER")
assert_status "providers: admin list is 200" "200" "$status"
admin_json=$(prov_admin)
if [ -z "$(echo "$admin_json" | jq -c "$PROV_SELECT" 2>/dev/null)" ]; then
  # run-integration.sh sets PROVIDERS_E2E=1: there the plugin must load.
  if [ "${PROVIDERS_E2E:-}" = "1" ]; then
    fail "providers: plugin ${PROV_ID} not loaded" "check the compose.e2e.yml mount and RPODDER_BASE_URL"
  else
    skip "provider tests" "plugin ${PROV_ID} not loaded (run through run-integration.sh)"
  fi
  return 0
fi
assert_json "providers: feeds are on" "$admin_json" '.feeds_enabled' "true"
assert_json "providers: the shell plugin is listed" "$admin_json" "$PROV_SELECT | .name" "Fake (sh)"
assert_json "providers: the shell plugin starts disabled" "$admin_json" "$PROV_SELECT | .enabled" "false"

# --- 2. An action under a private feed creates a stub for the first episode ---
status=$(http_post_status "${RPODDER_URL}/api/2/episodes/${RPODDER_USER}.json" -u "$AUTH_HEADER" \
  -d "[{\"podcast\":\"${PROV_PRIVATE_FEED}\",\"episode\":\"${PROV_STUB_EPISODE}\",\"action\":\"download\",\"timestamp\":\"2026-01-01T00:00:00\"}]")
assert_status "providers: action under a private feed before the sync" "200" "$status"

# --- 3. Enabling syncs both podcasts and adopts the stub ---
status=$(http_put_status "${RPODDER_URL}/api/admin/providers/${PROV_ID}" -u "$AUTH_HEADER" \
  -d "{\"enabled\":true,\"access\":\"users\",\"users\":[\"${RPODDER_USER}\"],\"config\":{\"token\":\"e2e\"}}")
assert_status "providers: enable the shell plugin" "200" "$status"

prov_synced() {
  local j
  j=$(prov_admin) || return 1
  [ "$(echo "$j" | jq -r "$PROV_SELECT | .podcasts")" = "2" ] \
    && [ "$(echo "$j" | jq -r "$PROV_SELECT | .syncing")" = "false" ]
}
wait_until "providers: first sync stores both podcasts" prov_synced \
  && pass "providers: first sync stores both podcasts"
admin_json=$(prov_admin)
assert_json "providers: the stub was adopted" "$admin_json" \
  "$PROV_SELECT | .last_sync_report.episodes_adopted" "1"
assert_json "providers: the token is not returned" "$admin_json" "$PROV_SELECT | .config.token" "null"
# The Status lamp reads the same rows, on this database.
features=$(http_body "${RPODDER_URL}/api/admin/features" -u "$AUTH_HEADER")
PROV_LAMP='[.features[] | select(.id == "plugins")] | first'
assert_json "providers: the plugins lamp is on" "$features" "$PROV_LAMP | .state" "on"
assert_json "providers: the plugins lamp names the enabled plugins" "$features" \
  "$PROV_LAMP | .reason | startswith(\"Enabled: \")" "true"
body=$(http_body "${RPODDER_URL}/api/2/episodes/${RPODDER_USER}.json?since=0" -u "$AUTH_HEADER")
assert_json "providers: the action keeps its podcast URL" "$body" \
  "[.actions[] | select(.episode == \"${PROV_STUB_EPISODE}\") | .podcast] | first" "$PROV_PRIVATE_FEED"

# --- 4. The user's feeds: tokened link, canonical URL, another user ---
PROV_MINE=".[] | select(.id == \"${PROV_ID}\")"
mine=$(http_body "${RPODDER_URL}/api/2/me/providers" -u "$AUTH_HEADER")
assert_json "providers: my card counts both podcasts" "$mine" "$PROV_MINE | .total" "2"
assert_json "providers: my card follows nothing yet" "$mine" "$PROV_MINE | .followed | length" "0"
assert_json "providers: my card has the plugin's icon" "$mine" \
  "$PROV_MINE | .icon_url | startswith(\"/api/2/me/providers/${PROV_ID}/icon?v=\")" "true"
page=$(http_body "${RPODDER_URL}/api/2/me/providers/${PROV_ID}/podcasts?q=Shell%20One" -u "$AUTH_HEADER")
FEED=$(echo "$page" | jq -r '.podcasts[0].feed_url')
CANON=$(echo "$page" | jq -r '.podcasts[0].url')
case "$FEED" in
  "${CANON}?token="*) pass "providers: the feed link is the canonical URL with a token" ;;
  *) fail "providers: the feed link is the canonical URL with a token" "feed_url '${FEED}', url '${CANON}'" ;;
esac

assert_status "providers: the tokened feed is readable without credentials" "200" "$(http_status "$FEED")"
items=$(curl -s "$FEED" 2>/dev/null | grep -o '<item>' | wc -l | tr -d ' ')
assert_json "providers: the feed has both episodes" "$items" '.' "2"
assert_status "providers: the canonical feed without a token is 401" "401" "$(http_status "$CANON")"

status=$(http_post_status "${RPODDER_URL}/api/admin/users" -u "$AUTH_HEADER" \
  -d "{\"username\":\"${PROV_USER_B}\",\"password\":\"${PROV_PASS_B}\"}")
if [ "$status" = "409" ]; then
  http_post_status "${RPODDER_URL}/api/admin/users/${PROV_USER_B}/password" -u "$AUTH_HEADER" \
    -d "{\"password\":\"${PROV_PASS_B}\"}" >/dev/null
  http_post_status "${RPODDER_URL}/api/admin/users/${PROV_USER_B}/activate" -u "$AUTH_HEADER" >/dev/null
fi
token_b=$(http_post_body "${RPODDER_URL}/api/2/me/feed-token" -u "$PROV_B_AUTH" | jq -r '.token')
if [ -n "$token_b" ] && [ "$token_b" != "null" ]; then
  assert_status "providers: a user without access gets 403 with their token" "403" \
    "$(http_status "${CANON}?token=${token_b}")"
else
  fail "providers: a user without access gets 403 with their token" "no feed token for ${PROV_USER_B}"
fi

# --- 5. A subscription with the tokened link; the directory hides the podcast ---
status=$(http_post_status "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${PROV_DEVICE}.json" \
  -u "$AUTH_HEADER" -d "{\"add\":[\"${FEED}\"],\"remove\":[]}")
assert_status "providers: subscribe with the tokened link" "200" "$status"
mine=$(http_body "${RPODDER_URL}/api/2/me/providers" -u "$AUTH_HEADER")
assert_json "providers: my card follows the podcast" "$mine" "$PROV_MINE | .followed | length" "1"
assert_json "providers: the followed row has the tokened link" "$mine" \
  "$PROV_MINE | .followed[0].feed_url" "$FEED"
body=$(http_body "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${PROV_DEVICE}.json?since=0" -u "$AUTH_HEADER")
assert_json "providers: changes return the tokened link" "$body" \
  "[.add[] | select(. == \"${FEED}\")] | length" "1"
body=$(http_body "${RPODDER_URL}/search.json?q=Shell")
assert_json "providers: search does not list provider podcasts" "$body" \
  "[.[] | select(.url | startswith(\"${CANON}\"))] | length" "0"
# The combined search lists them to a session that can read them, never anonymously
# (docs/specs/provider-search.md).
PROV_JAR=$(mktemp)
status=$(http_post_status "${RPODDER_URL}/api/2/auth/${RPODDER_USER}/login.json" \
  -u "$AUTH_HEADER" -c "$PROV_JAR")
assert_status "providers: cookie login" "200" "$status"
body=$(http_body "${RPODDER_URL}/api/2/search/all?q=Shell" -b "$PROV_JAR")
assert_json "providers: combined search lists the provider podcast to the session" "$body" \
  "[.providers[] | select(.id == \"${PROV_ID}\") | .podcasts[] | select(.url == \"${CANON}\")] | length" "1"
assert_json "providers: combined search never carries a token" "$body" \
  "[.. | strings | select(contains(\"token=\"))] | length" "0"
body=$(http_body "${RPODDER_URL}/api/2/search/all?q=Shell")
assert_json "providers: anonymous combined search lists no provider podcast" "$body" \
  ".providers | length" "0"
rm -f "$PROV_JAR"

# --- 6. OPML and txt, with and without the canonical header ---
opml=$(curl -s -u "$AUTH_HEADER" "${RPODDER_URL}/subscriptions/${RPODDER_USER}/${PROV_DEVICE}.opml" 2>/dev/null)
opml_feed=$(printf %s "$FEED" | sed 's/&/\&amp;/g')
if grep -qF "$opml_feed" <<<"$opml"; then pass "providers: OPML has the tokened link"
else fail "providers: OPML has the tokened link" "${FEED} not found"; fi
txt=$(curl -s -u "$AUTH_HEADER" "${RPODDER_URL}/subscriptions/${RPODDER_USER}/${PROV_DEVICE}.txt" 2>/dev/null)
if grep -qF "$FEED" <<<"$txt"; then pass "providers: txt has the tokened link"
else fail "providers: txt has the tokened link" "${FEED} not found"; fi
txt=$(curl -s -u "$AUTH_HEADER" -H 'X-Rpodder-Canonical-Feeds: 1' \
  "${RPODDER_URL}/subscriptions/${RPODDER_USER}/${PROV_DEVICE}.txt" 2>/dev/null)
if grep -qF "$CANON" <<<"$txt" && ! grep -q 'token=' <<<"$txt"; then
  pass "providers: txt with the header has the canonical URL and no token"
else
  fail "providers: txt with the header has the canonical URL and no token" "got: ${txt}"
fi

# --- 7. The feed updater skips an own feed ---
resp=$(curl -s -X POST -u "$AUTH_HEADER" -w '\n%{http_code}' \
  "${RPODDER_URL}/api/admin/feeds/update/single?url=$(prov_enc "$CANON")" 2>/dev/null)
status=${resp##*$'\n'}
body=${resp%$'\n'*}
assert_status "providers: single feed update of an own feed is 200" "200" "$status"
assert_json "providers: single feed update skips an own feed" "$body" '.status' "skipped"

# --- 8. Catalogue pages and the icon (docs/specs/providers-tessere.md) ---
PROV_PAGES="${RPODDER_URL}/api/2/me/providers/${PROV_ID}/podcasts"
PROV_ICON="${RPODDER_URL}/api/2/me/providers/${PROV_ID}/icon"
page=$(http_body "${PROV_PAGES}?limit=1" -u "$AUTH_HEADER")
assert_json "providers: a page of one has one row" "$page" '.podcasts | length' "1"
assert_json "providers: an unfiltered page matches both podcasts" "$page" '.matched' "2"
assert_json "providers: a page carries the catalogue total" "$page" '.total' "2"
page=$(http_body "${PROV_PAGES}?q=Shell%20One" -u "$AUTH_HEADER")
assert_json "providers: the filter matches one title" "$page" '.matched' "1"
page=$(http_body "${PROV_PAGES}?q=zzz" -u "$AUTH_HEADER")
assert_json "providers: a filter with no match matches nothing" "$page" '.matched' "0"

icon=$(curl -s -o /dev/null -w '%{http_code} %{content_type}' -u "$AUTH_HEADER" "$PROV_ICON" 2>/dev/null)
assert_status "providers: the icon is served" "200" "${icon%% *}"
if [ "${icon#* }" = "image/png" ]; then pass "providers: the icon is a PNG"
else fail "providers: the icon is a PNG" "content-type '${icon#* }'"; fi
assert_status "providers: the icon ignores its version" "200" \
  "$(http_status -u "$AUTH_HEADER" "${PROV_ICON}?v=anything")"
assert_status "providers: a user without access gets no catalogue page" "404" \
  "$(http_status -u "$PROV_B_AUTH" "$PROV_PAGES")"
assert_status "providers: a user without access gets no icon" "404" \
  "$(http_status -u "$PROV_B_AUTH" "$PROV_ICON")"

body=$(http_body "${RPODDER_URL}/api/2/data/podcast.json?url=$(prov_enc "$FEED")" -u "$AUTH_HEADER")
assert_json "providers: podcast.json with the tokened link names its provider" "$body" \
  '.provider.id' "$PROV_ID"
assert_status "providers: podcast.json with the tokened link needs credentials" "404" \
  "$(http_status "${RPODDER_URL}/api/2/data/podcast.json?url=$(prov_enc "$FEED")")"
