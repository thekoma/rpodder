# Ad detection fixes: a pre-roll spot found through ONE other podcast, and the
# pre-roll slot learned for an episode whose own pre-roll is unique.
#
#   preroll-a ep1-3: [pre-roll 0-16 s][2.5 s silence][ident 18.5-28.5 s][programme]
#     ep1-2 pre-roll = clip pre_spot; ep3 pre-roll = pre_unique (seen nowhere).
#   preroll-b ep1-3: ep1 has pre_spot mid-roll at 60-76 s; ep2-3 are programme only.
#
# Requires the mock-rss service (profile: test). Run through run-integration.sh
# (backfill 4, start delay 0, so all three preroll-a episodes are analysed).

MOCK_URL="${MOCK_URL:-http://host.docker.internal:8888}"
MOCK_FEED_HOST="${MOCK_FEED_HOST:-http://mock-rss:8888}"
PRE_DEVICE="e2e-preroll"
PRE_TOL=1.5   # seconds, edges found by cross evidence

if ! curl -sf "${MOCK_URL}/stats" >/dev/null 2>&1; then
  skip "preroll tests" "mock RSS server not running on ${MOCK_URL}"
  return 0
fi
status=$(http_status "${RPODDER_URL}/api/admin/analysis" -u "$AUTH_HEADER")
if [ "$status" != "200" ] || [ "$(http_body "${RPODDER_URL}/api/admin/analysis" -u "$AUTH_HEADER" | jq -r '.enabled')" != "true" ]; then
  skip "preroll tests" "audio analysis not available or disabled (admin status ${status})"
  return 0
fi

PRE_A="${MOCK_FEED_HOST}/feed/preroll-a"
PRE_B="${MOCK_FEED_HOST}/feed/preroll-b"
pre_enc() { printf %s "$1" | jq -sRr @uri; }
PRE_A_ENC=$(pre_enc "$PRE_A"); PRE_B_ENC=$(pre_enc "$PRE_B")

pre_episodes() { http_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=$1" -u "$AUTH_HEADER"; }
pre_episode_url() { pre_episodes "$1" | jq -r --arg t "$2" '.episodes[] | select(.title == $t) | .url'; }
pre_segments() { # feed-url episode-url
  http_body "${RPODDER_URL}/api/2/me/segments?podcast=$(pre_enc "$1")&episode=$(pre_enc "$2")" -u "$AUTH_HEADER"
}
pre_status() { pre_segments "$1" "$2" | jq -r '.status'; }
pre_settled() { # feed-url episode-url allowed-statuses
  local s; s=$(pre_status "$1" "$2")
  case " $3 " in *" $s "*) return 0 ;; esac
  return 1
}

# jq: an ad starting within PRE_TOL of 0 and ending between $1 and $2 seconds
leading_ad() {
  echo "any(.segments[]?; .kind == \"ad\" and (.start_ms / 1000) <= ${PRE_TOL} and (.end_ms / 1000) >= $1 and (.end_ms / 1000) <= $2)"
}
has_leading_ad() { # feed episode min_end max_end
  [ "$(pre_segments "$1" "$2" | jq -r "$(leading_ad "$3" "$4")")" = "true" ]
}

# --- preroll-b first: its 3 episodes must be analysed before preroll-a arrives ---
# (as in real life, the cross evidence exists when the pre-roll feed is read, so
# the three preroll-a episodes are recomputed together in one batch)
pre_subscribe_refresh() { # feed-url
  http_post_body "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${PRE_DEVICE}.json" \
    -u "$AUTH_HEADER" -d "{\"add\":[\"$1\"],\"remove\":[]}" >/dev/null
  status=$(http_post_status "${RPODDER_URL}/api/admin/feeds/update/single?url=$(pre_enc "$1")" -u "$AUTH_HEADER")
  assert_status "preroll: refresh $(basename "$1")" "200" "$status"
}
indexed() { [ "$(pre_episodes "$1" | jq '[.episodes[] | select(.url != null)] | length')" = "$2" ]; }

pre_subscribe_refresh "$PRE_B"
WAIT_UNTIL_MAX=60 wait_until "preroll: preroll-b indexed" indexed "$PRE_B_ENC" 3
B1=$(pre_episode_url "$PRE_B_ENC" "Preroll B ep1")
B2=$(pre_episode_url "$PRE_B_ENC" "Preroll B ep2")
B3=$(pre_episode_url "$PRE_B_ENC" "Preroll B ep3")
b_settled() {
  pre_settled "$PRE_B" "$B1" "done learning" && pre_settled "$PRE_B" "$B2" "done learning" \
    && pre_settled "$PRE_B" "$B3" "done learning"
}
WAIT_UNTIL_MAX=300 wait_until "preroll: preroll-b episodes analysed" b_settled

# --- then preroll-a ---
pre_subscribe_refresh "$PRE_A"
WAIT_UNTIL_MAX=60 wait_until "preroll: preroll-a indexed" indexed "$PRE_A_ENC" 3

A1=$(pre_episode_url "$PRE_A_ENC" "Preroll A ep1")
A2=$(pre_episode_url "$PRE_A_ENC" "Preroll A ep2")
A3=$(pre_episode_url "$PRE_A_ENC" "Preroll A ep3")

# --- All three preroll-a episodes analysed ---
all_settled() {
  pre_settled "$PRE_A" "$A1" "done" && pre_settled "$PRE_A" "$A2" "done" \
    && pre_settled "$PRE_A" "$A3" "done"
}
WAIT_UNTIL_MAX=300 wait_until "preroll: all preroll-a episodes analysed" all_settled

# The cross match and the learned slot land on recompute, which can follow the
# last job by a moment. The pre-roll ends at 16 s; the learned slot of ep3 ends
# where the ident starts (about 18.5 s).
ep1_ad() { has_leading_ad "$PRE_A" "$A1" 14.5 17.5; }
ep2_ad() { has_leading_ad "$PRE_A" "$A2" 14.5 17.5; }
ep3_ad() { has_leading_ad "$PRE_A" "$A3" 16.5 20.5; }
# jq: an ad covering the middle of the ident (22-24 s)
ident_ad='any(.segments[]?; .kind == "ad" and .start_ms <= 22000 and .end_ms >= 24000)'
WAIT_UNTIL_MAX=180 wait_until "preroll: ep1 pre-roll is an ad" ep1_ad
WAIT_UNTIL_MAX=180 wait_until "preroll: ep2 pre-roll is an ad" ep2_ad
WAIT_UNTIL_MAX=180 wait_until "preroll: ep3 pre-roll is an ad (learned slot)" ep3_ad

# --- Assertions ---
body=$(pre_segments "$PRE_A" "$A1")
assert_json "preroll-a ep1: leading ad ends at 16 s" "$body" "$(leading_ad 14.5 17.5)" "true"
assert_json "preroll-a ep1: the ident is not an ad" "$body" "$ident_ad" "false"
body=$(pre_segments "$PRE_A" "$A2")
assert_json "preroll-a ep2: leading ad ends at 16 s" "$body" "$(leading_ad 14.5 17.5)" "true"
assert_json "preroll-a ep2: the ident is not an ad" "$body" "$ident_ad" "false"

# ep3's own pre-roll matches nothing: only the learned slot can label it
body=$(pre_segments "$PRE_A" "$A3")
assert_json "preroll-a ep3: learned leading ad ends at the ident" "$body" "$(leading_ad 16.5 20.5)" "true"
assert_json "preroll-a ep3: the ident is not an ad" "$body" "$ident_ad" "false"

# The shared spot in preroll-b is an ad through one other podcast
body=$(pre_segments "$PRE_B" "$B1")
assert_json "preroll-b ep1: shared spot is an ad at 60-76 s" "$body" \
  "any(.segments[]?; .kind == \"ad\" and ((.start_ms / 1000 - 60) | fabs) <= ${PRE_TOL} and ((.end_ms / 1000 - 76) | fabs) <= ${PRE_TOL})" "true"
