# Analysis on request (podcast page): POST /api/2/me/analysis/requests, the
# `analysis` object in episodes.json (read here with a session cookie; on a
# public directory Basic Auth does not show it), and the per-user
# daily cap holding a requested job while other jobs keep running.
#
# Requires the mock-rss service (profile: test). Run through run-integration.sh,
# which sets RPODDER_ANALYSIS_BACKFILL_EPISODES=4, ..._START_DELAY_MAX_MINUTES=0
# and RPODDER_ANALYSIS_USER_DAILY_MB=1 for the rpodder container. The single
# default worker makes the order below deterministic.

MOCK_URL="${MOCK_URL:-http://host.docker.internal:8888}"
MOCK_FEED_HOST="${MOCK_FEED_HOST:-http://mock-rss:8888}"
REQ_DEVICE="e2e-req"

if ! curl -sf "${MOCK_URL}/stats" >/dev/null 2>&1; then
  skip "analysis request tests" "mock RSS server not running on ${MOCK_URL}"
  return 0
fi
status=$(http_status "${RPODDER_URL}/api/admin/analysis" -u "$AUTH_HEADER")
if [ "$status" != "200" ] || [ "$(http_body "${RPODDER_URL}/api/admin/analysis" -u "$AUTH_HEADER" | jq -r '.enabled')" != "true" ]; then
  skip "analysis request tests" "audio analysis not available or disabled (admin status ${status})"
  return 0
fi

REQ_FEED="${MOCK_FEED_HOST}/feed/jingle-req"
req_enc() { printf %s "$1" | jq -sRr @uri; }
REQ_ENC=$(req_enc "$REQ_FEED")
REQ_JAR=$(mktemp)

# Cookie login (episodes.json shows `analysis` for a session user only)
status=$(http_post_status "${RPODDER_URL}/api/2/auth/${RPODDER_USER}/login.json" \
  -u "$AUTH_HEADER" -c "$REQ_JAR")
assert_status "requests: cookie login" "200" "$status"

cookie_body() { curl -s -b "$REQ_JAR" "$1"; }
req_episodes() { cookie_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=${REQ_ENC}&per_page=30"; }
req_field() { # title jq-expr-on-episode
  req_episodes | jq -r --arg t "$1" ".episodes[] | select(.title == \$t) | $2"
}
req_state() { req_field "$1" '.analysis.state // "absent"'; }
req_state_is() { # title state...
  local s t="$1"; s=$(req_state "$t"); shift
  for want in "$@"; do [ "$s" = "$want" ] && return 0; done
  return 1
}

# --- Subscribe and refresh (backfill queues the newest 4: episodes 3 to 6) ---
http_post_body "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${REQ_DEVICE}.json" \
  -u "$AUTH_HEADER" -d "{\"add\":[\"${REQ_FEED}\"],\"remove\":[]}" >/dev/null
status=$(http_post_status "${RPODDER_URL}/api/admin/feeds/update/single?url=${REQ_ENC}" -u "$AUTH_HEADER")
assert_status "requests: refresh jingle-req" "200" "$status"

req_indexed() {
  [ "$(req_episodes | jq '[.episodes[] | select(.url != null)] | length')" = "6" ]
}
WAIT_UNTIL_MAX=60 wait_until "requests: jingle-req indexed" req_indexed

EP1=$(req_field "Jingle Requests ep1" '.url')
EP2=$(req_field "Jingle Requests ep2" '.url')

post_request() { # episode-url following
  http_post_body "${RPODDER_URL}/api/2/me/analysis/requests" -u "$AUTH_HEADER" \
    -d "{\"podcast\":\"${REQ_FEED}\",\"episode\":\"$1\",\"following\":$2}"
}

# --- Request episode 1 and the next one ---
body=$(post_request "$EP1" 1)
assert_json "request ep1: result queued" "$body" '.result' "queued"
assert_json "request ep1: two jobs queued" "$body" '.queued' "2"

for t in "Jingle Requests ep1" "Jingle Requests ep2"; do
  state=$(req_state "$t")
  if [ "$state" != "none" ] && [ "$state" != "absent" ] && [ -n "$state" ]; then
    pass "request: ${t} is not none right after (${state})"
  else
    fail "request: ${t} is not none right after" "state '${state}'"
  fi
done

# --- Episode 1 runs first (soon); its 2.4 MB use up the 1 MB user cap ---
ep1_analysed() { req_state_is "Jingle Requests ep1" learning done; }
WAIT_UNTIL_MAX=360 wait_until "request: ep1 analysed" ep1_analysed

# --- Episode 2 is held by the user cap while the backfill jobs run on ---
ep2_waiting() {
  [ "$(req_state "Jingle Requests ep2")" = "waiting" ] \
    && [ "$(req_field "Jingle Requests ep2" '.analysis.reason')" = "user_cap" ]
}
WAIT_UNTIL_MAX=120 wait_until "request: ep2 waiting on the user cap" ep2_waiting

backfill_done() {
  for n in 3 4 5 6; do
    req_state_is "Jingle Requests ep${n}" learning done || return 1
  done
}
WAIT_UNTIL_MAX=360 wait_until "request: backfill jobs finish despite the held request" backfill_done
assert_json "request: ep2 still waiting on the user cap" "$(req_episodes)" \
  '.episodes[] | select(.title == "Jingle Requests ep2") | .analysis | "\(.state) \(.reason)"' \
  "waiting user_cap"
assert_json "request: waiting row carries resumes_at" "$(req_episodes)" \
  '.episodes[] | select(.title == "Jingle Requests ep2") | .analysis.resumes_at != null' "true"

# --- A second request on episode 2 is "already" ---
body=$(post_request "$EP2" 0)
assert_json "request ep2 again: already" "$body" '.result' "already"
assert_json "request ep2 again: nothing queued" "$body" '.queued' "0"

# --- Errors and visibility ---
status=$(http_post_status "${RPODDER_URL}/api/2/me/analysis/requests" \
  -d "{\"podcast\":\"${REQ_FEED}\",\"episode\":\"${EP1}\"}")
assert_status "request: requires auth" "401" "$status"

status=$(http_post_status "${RPODDER_URL}/api/2/me/analysis/requests" -u "$AUTH_HEADER" \
  -d "{\"podcast\":\"${REQ_FEED}\",\"episode\":\"${MOCK_FEED_HOST}/media/jingle-req-99.wav\"}")
assert_status "request: unknown episode" "404" "$status"

status=$(http_post_status "${RPODDER_URL}/api/2/me/analysis/requests" -u "$AUTH_HEADER" \
  -d "{\"podcast\":\"${REQ_FEED}\",\"episode\":\"${EP1}\",\"following\":6}")
assert_status "request: following 6 is rejected" "400" "$status"

anon=$(curl -s "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=${REQ_ENC}&per_page=30")
assert_json "episodes.json without a cookie: no analysis field" "$anon" \
  'any(.episodes[]?; has("analysis"))' "false"
assert_json "episodes.json without a cookie: episodes listed" "$anon" '(.episodes | length) == 6' "true"

rm -f "$REQ_JAR"
