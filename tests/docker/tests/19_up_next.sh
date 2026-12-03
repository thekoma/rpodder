# Up next (player phase C): GET/POST/PUT/DELETE /api/2/me/up-next on the real
# router and both databases. A user of its own follows the static feed, so
# unsubscribing it here touches no other script's subscriptions.
#
# Requires the mock-rss service (profile: test).

MOCK_URL="${MOCK_URL:-http://host.docker.internal:8888}"
MOCK_FEED_HOST="${MOCK_FEED_HOST:-http://mock-rss:8888}"
UN_USER="e2e-upnext"
UN_PASS="upnext-pass"
UN_AUTH="${UN_USER}:${UN_PASS}"
UN_DEVICE="e2e-upnext"

if ! curl -sf "${MOCK_URL}/stats" >/dev/null 2>&1; then
  skip "up next tests" "mock RSS server not running on ${MOCK_URL}"
  return 0
fi

# Fresh user (admin endpoint; on a re-run reset its password instead)
status=$(http_post_status "${RPODDER_URL}/api/admin/users" -u "$AUTH_HEADER" \
  -d "{\"username\":\"${UN_USER}\",\"password\":\"${UN_PASS}\"}")
if [ "$status" = "409" ]; then
  http_post_status "${RPODDER_URL}/api/admin/users/${UN_USER}/password" -u "$AUTH_HEADER" \
    -d "{\"password\":\"${UN_PASS}\"}" >/dev/null
  http_post_status "${RPODDER_URL}/api/admin/users/${UN_USER}/activate" -u "$AUTH_HEADER" >/dev/null
fi

UN_FEED="${MOCK_FEED_HOST}/feed/static"
UN_ENC=$(printf %s "$UN_FEED" | jq -sRr @uri)
UN_API="${RPODDER_URL}/api/2/me/up-next"
UN_ORDER='[.items[].title] | join(",")'

un_subscribe() { # add|remove
  local add='[]' remove='[]'
  if [ "$1" = "add" ]; then add="[\"${UN_FEED}\"]"; else remove="[\"${UN_FEED}\"]"; fi
  http_post_status "${RPODDER_URL}/api/2/subscriptions/${UN_USER}/${UN_DEVICE}.json" \
    -u "$UN_AUTH" -d "{\"add\":${add},\"remove\":${remove}}"
}

# --- Subscribe, refresh, wait for the two episodes ---
status=$(un_subscribe add)
assert_status "up next: subscribe" "200" "$status"
status=$(http_post_status "${RPODDER_URL}/api/admin/feeds/update/single?url=${UN_ENC}" -u "$AUTH_HEADER")
assert_status "up next: refresh static feed" "200" "$status"

un_episodes() {
  http_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=${UN_ENC}" -u "$UN_AUTH"
}
un_indexed() {
  [ "$(un_episodes | jq '[.episodes[] | select(.url != null)] | length')" = "2" ]
}
WAIT_UNTIL_MAX=60 wait_until "up next: static feed episodes indexed" un_indexed

EP1=$(un_episodes | jq -r '.episodes[] | select(.title == "Episode 1") | .url')
EP2=$(un_episodes | jq -r '.episodes[] | select(.title == "Episode 2") | .url')

un_add() { # episode-url at -> body
  http_post_body "$UN_API" -u "$UN_AUTH" -d "{\"podcast\":\"${UN_FEED}\",\"episode\":\"$1\",\"at\":\"$2\"}"
}
un_add_status() { # episode-url at -> status
  http_post_status "$UN_API" -u "$UN_AUTH" -d "{\"podcast\":\"${UN_FEED}\",\"episode\":\"$1\",\"at\":\"$2\"}"
}
un_list() { http_body "$UN_API" -u "$UN_AUTH"; }

# --- Auth ---
status=$(http_status "$UN_API")
assert_status "up next: requires auth" "401" "$status"

# Start from an empty list (a re-run keeps the user's rows)
curl -s -o /dev/null -X DELETE "$UN_API" -u "$UN_AUTH"
body=$(un_list)
assert_json "up next: empty list" "$body" '.items | length' "0"
assert_json "up next: max is 500" "$body" '.max' "500"

# --- Add, move to the head, unchanged ---
body=$(un_add "$EP1" end)
assert_json "up next: add ep1 at the end is added" "$body" '.result' "added"
body=$(un_add "$EP2" next)
assert_json "up next: add ep2 next is added" "$body" '.result' "added"
assert_json "up next: ep2 plays first" "$body" "$UN_ORDER" "Episode 2,Episode 1"
assert_json "up next: item carries the podcast url" "$body" '.items[0].podcast_url' "$UN_FEED"
assert_json "up next: item carries the episode url" "$body" '.items[0].episode_url' "$EP2"
body=$(un_add "$EP1" next)
assert_json "up next: ep1 next again is moved" "$body" '.result' "moved"
assert_json "up next: ep1 now first" "$body" "$UN_ORDER" "Episode 1,Episode 2"
body=$(un_add "$EP1" end)
assert_json "up next: ep1 at the end when present is unchanged" "$body" '.result' "unchanged"

# --- Validation ---
status=$(un_add_status "$EP1" middle)
assert_status "up next: unknown at is rejected" "400" "$status"
status=$(un_add_status "${MOCK_FEED_HOST}/audio/static-ep99.mp3" end)
assert_status "up next: unknown episode" "404" "$status"

# --- Reorder (PUT carries the whole order) ---
E1=$(un_list | jq -r '.items[] | select(.title == "Episode 1") | .episode_id')
E2=$(un_list | jq -r '.items[] | select(.title == "Episode 2") | .episode_id')
body=$(http_put_body "$UN_API" -u "$UN_AUTH" -d "{\"episode_ids\":[\"${E2}\",\"${E1}\"]}")
assert_json "up next: reorder puts ep2 first" "$body" "$UN_ORDER" "Episode 2,Episode 1"
assert_json "up next: reorder survives a read" "$(un_list)" "$UN_ORDER" "Episode 2,Episode 1"

# --- Another user does not see the list ---
other=$(http_body "$UN_API" -u "$AUTH_HEADER")
assert_json "up next: another user's list is separate" "$other" \
  "[.items[] | select(.episode_id == \"${E1}\" or .episode_id == \"${E2}\")] | length" "0"

# --- Unsubscribed podcasts are left out on read, and kept ---
status=$(un_subscribe remove)
assert_status "up next: unsubscribe" "200" "$status"
assert_json "up next: items of an unfollowed podcast are hidden" "$(un_list)" '.items | length' "0"
status=$(un_add_status "$EP1" end)
assert_status "up next: adding from an unfollowed podcast is forbidden" "403" "$status"
status=$(un_subscribe add)
assert_status "up next: subscribe again" "200" "$status"
assert_json "up next: the items come back in their order" "$(un_list)" "$UN_ORDER" "Episode 2,Episode 1"

# --- Remove one, then clear ---
body=$(curl -sf -X DELETE "${UN_API}/${E2}" -u "$UN_AUTH")
assert_json "up next: remove leaves ep1" "$body" "$UN_ORDER" "Episode 1"
status=$(http_status -X DELETE "${UN_API}/not-a-uuid" -u "$UN_AUTH")
assert_status "up next: remove with a bad id" "400" "$status"
body=$(curl -sf -X DELETE "$UN_API" -u "$UN_AUTH")
assert_json "up next: clear empties the list" "$body" '.items | length' "0"

curl -s -o /dev/null -X DELETE "${RPODDER_URL}/api/admin/users/${UN_USER}" -u "$AUTH_HEADER"
