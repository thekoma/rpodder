# Audio analysis (skip segments, phases 1 and 3): intro/outro/ad detection on
# the synthetic jingle feeds, cross-podcast evidence, chapters mirror, admin
# endpoints, re-analyse, segment reports, copies with other ads (dynamic ad
# insertion) and purge.
#
# Requires the mock-rss service (profile: test). Run through run-integration.sh,
# which sets RPODDER_ANALYSIS_BACKFILL_EPISODES=4 and
# RPODDER_ANALYSIS_START_DELAY_MAX_MINUTES=0 for the rpodder container.

MOCK_URL="${MOCK_URL:-http://host.docker.internal:8888}"
MOCK_FEED_HOST="${MOCK_FEED_HOST:-http://mock-rss:8888}"
SEG_DEVICE="e2e-seg"
SEG_USER="e2e-segments"
SEG_PASS="seg-pass"
SEG_TOL=1.5   # seconds of tolerance on every segment edge

if ! curl -sf "${MOCK_URL}/stats" >/dev/null 2>&1; then
  skip "segments tests" "mock RSS server not running on ${MOCK_URL}"
  return 0
fi

status=$(http_status "${RPODDER_URL}/api/admin/analysis" -u "$AUTH_HEADER")
if [ "$status" != "200" ] || [ "$(http_body "${RPODDER_URL}/api/admin/analysis" -u "$AUTH_HEADER" | jq -r '.enabled')" != "true" ]; then
  skip "segments tests" "audio analysis not available or disabled (admin status ${status})"
  return 0
fi

FEED_A="${MOCK_FEED_HOST}/feed/jingle-a"
FEED_B="${MOCK_FEED_HOST}/feed/jingle-b"
FEED_C="${MOCK_FEED_HOST}/feed/jingle-c"
enc() { printf %s "$1" | jq -sRr @uri; }
ENC_A=$(enc "$FEED_A"); ENC_B=$(enc "$FEED_B"); ENC_C=$(enc "$FEED_C")

# Like wait_until, but with a caller-chosen limit (analysis of six 150 s
# episodes can outlast the helper's 60 s cap). Polls every 3 s.
seg_wait() { # label timeout_seconds command...
  local label="$1" limit="$2"; shift 2
  local elapsed=0
  while [ "$elapsed" -lt "$limit" ]; do
    if "$@" 2>/dev/null; then return 0; fi
    sleep 3
    elapsed=$((elapsed + 3))
  done
  fail "$label" "timed out after ${elapsed}s"
  return 1
}

episodes_of() { # encoded-feed-url
  http_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=$1" -u "$AUTH_HEADER"
}
episode_url() { # encoded-feed-url title -> enclosure URL the player would play
  episodes_of "$1" | jq -r --arg t "$2" '.episodes[] | select(.title == $t) | .url'
}
segments_of() { # feed-url episode-url
  http_body "${RPODDER_URL}/api/2/me/segments?podcast=$(enc "$1")&episode=$(enc "$2")" -u "$AUTH_HEADER"
}
segment_status() { segments_of "$1" "$2" | jq -r '.status'; }
mock_jingle_gets() { curl -sf "${MOCK_URL}/stats" | jq -r '.jingle_media'; }
admin_analysis() { http_body "${RPODDER_URL}/api/admin/analysis" -u "$AUTH_HEADER"; }

# jq filter: is there a segment of kind $1 with both edges within SEG_TOL of $2 s and $3 s?
seg_filter() { # kind start_s end_s
  echo "any(.segments[]?; .kind == \"$1\" and ((.start_ms / 1000 - $2) | fabs) <= ${SEG_TOL} and ((.end_ms / 1000 - $3) | fabs) <= ${SEG_TOL})"
}
has_seg() { # json kind start end
  [ "$(echo "$1" | jq -r "$(seg_filter "$2" "$3" "$4")")" = "true" ]
}
assert_seg() { # label json kind start end
  local label="$1" json="$2"; shift 2
  assert_json "$label" "$json" "$(seg_filter "$@")" "true"
}

JINGLE_BASE=$(mock_jingle_gets)

# --- 1. Subscribe the test user to a, b and c and refresh each as admin ---
for feed in "$FEED_A" "$FEED_B" "$FEED_C"; do
  http_post_body "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${SEG_DEVICE}.json" \
    -u "$AUTH_HEADER" -d "{\"add\":[\"${feed}\"],\"remove\":[]}" >/dev/null
  status=$(http_post_status "${RPODDER_URL}/api/admin/feeds/update/single?url=$(enc "$feed")" -u "$AUTH_HEADER")
  assert_status "segments: refresh $(basename "$feed")" "200" "$status"
done

feed_indexed() { # encoded-feed-url expected-episode-count
  [ "$(episodes_of "$1" | jq '[.episodes[] | select(.url != null)] | length')" = "$2" ]
}
seg_wait "segments: jingle-a indexed" 60 feed_indexed "$ENC_A" 4
seg_wait "segments: jingle-b indexed" 60 feed_indexed "$ENC_B" 1
seg_wait "segments: jingle-c indexed" 60 feed_indexed "$ENC_C" 1

A1=$(episode_url "$ENC_A" "Jingle A ep1"); A2=$(episode_url "$ENC_A" "Jingle A ep2")
A3=$(episode_url "$ENC_A" "Jingle A ep3"); A4=$(episode_url "$ENC_A" "Jingle A ep4")
B1=$(episode_url "$ENC_B" "Jingle B ep1"); C1=$(episode_url "$ENC_C" "Jingle C ep1")

# --- 2. All six episodes analysed (b and c have a single episode: "learning" is fine) ---
settled() { # feed-url episode-url allowed-statuses (space separated)
  local s; s=$(segment_status "$1" "$2")
  case " $3 " in *" $s "*) return 0 ;; esac
  return 1
}
all_settled() {
  settled "$FEED_A" "$A1" "done" && settled "$FEED_A" "$A2" "done" \
    && settled "$FEED_A" "$A3" "done" && settled "$FEED_A" "$A4" "done" \
    && settled "$FEED_B" "$B1" "done learning" && settled "$FEED_C" "$C1" "done learning"
}
seg_wait "segments: all six episodes analysed" 360 all_settled

# a/ep4's ad comes from cross-podcast evidence: a is recomputed once b and c are
# fingerprinted, which can land a moment after the last job finished.
a4_has_spot() { has_seg "$(segments_of "$FEED_A" "$A4")" ad 80 96; }
seg_wait "segments: a/ep4 cross-podcast ad appears" 120 a4_has_spot

# --- 3. Segment edges (±${SEG_TOL} s) ---
body=$(segments_of "$FEED_A" "$A4")
assert_json "a/ep4: status done" "$body" '.status' "done"
assert_json "a/ep4: has segments" "$body" '(.segments | length) > 0' "true"
assert_seg "a/ep4: intro 0.5-12.5 s" "$body" intro 0.5 12.5
assert_seg "a/ep4: outro 139.6-149.6 s" "$body" outro 139.6 149.6
assert_seg "a/ep4: ad at spot2 80-96 s" "$body" ad 80 96
body=$(segments_of "$FEED_A" "$A1")
assert_seg "a/ep1: ad 40-60 s" "$body" ad 40 60

# --- 4. has_segments in episodes.json ---
eps=$(episodes_of "$ENC_A")
assert_json "episodes.json: ep1 has_segments" "$eps" \
  '.episodes[] | select(.title == "Jingle A ep1") | .has_segments' "true"
assert_json "episodes.json: ep4 has_segments" "$eps" \
  '.episodes[] | select(.title == "Jingle A ep4") | .has_segments' "true"

# --- 5. Chapters mirror: the ad of ep1 is an advertisement chapter ---
chapters=$(http_body "${RPODDER_URL}/api/2/chapters/${RPODDER_USER}.json?podcast=$(enc "$FEED_A")&episode=$(enc "$A1")" -u "$AUTH_HEADER")
assert_json "chapters: ep1 has an advertisement chapter" "$chapters" \
  'any(.chapters[]?; .advertisement == true)' "true"

# --- 6. /me/segments requires auth ---
status=$(http_status "${RPODDER_URL}/api/2/me/segments?podcast=${ENC_A}&episode=$(enc "$A1")")
assert_status "segments: requires auth" "401" "$status"

# --- 7. Chapters of another user are forbidden ---
status=$(http_status "${RPODDER_URL}/api/2/chapters/someone-else.json?podcast=${ENC_A}&episode=$(enc "$A1")" -u "$AUTH_HEADER")
assert_status "chapters: another username is forbidden" "403" "$status"

# --- 8. A non-admin user cannot reach the admin endpoints ---
status=$(http_post_status "${RPODDER_URL}/api/admin/users" -u "$AUTH_HEADER" \
  -d "{\"username\":\"${SEG_USER}\",\"password\":\"${SEG_PASS}\"}")
if [ "$status" = "409" ]; then
  http_post_status "${RPODDER_URL}/api/admin/users/${SEG_USER}/password" -u "$AUTH_HEADER" \
    -d "{\"password\":\"${SEG_PASS}\"}" >/dev/null
  http_post_status "${RPODDER_URL}/api/admin/users/${SEG_USER}/activate" -u "$AUTH_HEADER" >/dev/null
fi
status=$(http_status "${RPODDER_URL}/api/admin/analysis" -u "${SEG_USER}:${SEG_PASS}")
assert_status "admin analysis: non-admin is forbidden" "403" "$status"
curl -s -o /dev/null -X DELETE "${RPODDER_URL}/api/admin/users/${SEG_USER}" -u "$AUTH_HEADER"

# --- 9. Admin stats and the number of media fetches ---
stats=$(admin_analysis)
assert_json "admin analysis: done >= 6" "$stats" '.done >= 6' "true"
assert_json "admin analysis: analysis enabled" "$stats" '.enabled' "true"
assert_json "mock-rss: each episode fetched once" "$(( $(mock_jingle_gets) - JINGLE_BASE ))" '.' "6"

# --- 10. Re-analyse a: four jobs requeued. With the episode cache on, the
# re-analysis reads the files the first analysis kept (no new fetch); with it
# off, it downloads the four episodes again. ---
if [ "$(http_body "${RPODDER_URL}/api/admin/cache" -u "$AUTH_HEADER" | jq -r '.backend')" = "off" ]; then
  REANALYSIS_GETS=10
else
  REANALYSIS_GETS=6
fi
body=$(http_post_body "${RPODDER_URL}/api/admin/analysis/reanalyse?podcast=${ENC_A}" -u "$AUTH_HEADER")
assert_json "reanalyse a: requeued 4" "$body" '.requeued' "4"
reanalysed() {
  [ "$(( $(mock_jingle_gets) - JINGLE_BASE ))" = "$REANALYSIS_GETS" ] \
    && settled "$FEED_A" "$A1" "done" && settled "$FEED_A" "$A2" "done" \
    && settled "$FEED_A" "$A3" "done" && settled "$FEED_A" "$A4" "done"
}
seg_wait "segments: a re-analysed (${REANALYSIS_GETS} fetches, all done)" 240 reanalysed
assert_json "mock-rss: ${REANALYSIS_GETS} fetches after re-analysis" "$(( $(mock_jingle_gets) - JINGLE_BASE ))" '.' "$REANALYSIS_GETS"
assert_seg "a/ep4: ad still at 80-96 s after re-analysis" "$(segments_of "$FEED_A" "$A4")" ad 80 96

# --- 11. Reports: the admin test user reports ep1's ad, which is suppressed ---
REPORT_URL="${RPODDER_URL}/api/2/me/segments/report"
AD_ID=$(segments_of "$FEED_A" "$A1" | jq -r '[.segments[] | select(.kind == "ad")][0].id')
ad_state() { segments_of "$FEED_A" "$A1" | jq -c --arg id "$AD_ID" \
  '.segments[] | select(.id == $id) | {reported_by_me, suppressed}'; }
ep1_chapters() {
  http_body "${RPODDER_URL}/api/2/chapters/${RPODDER_USER}.json?podcast=${ENC_A}&episode=$(enc "$A1")" -u "$AUTH_HEADER"
}
body=$(http_post_body "$REPORT_URL" -u "$AUTH_HEADER" -d "{\"segment_id\":\"${AD_ID}\"}")
assert_json "report: ep1 ad reported" "$body" '.reported' "true"
assert_json "report: ep1 ad suppressed (admin report)" "$(ad_state)" \
  '.reported_by_me and .suppressed' "true"
assert_json "report: ep1 chapters lose the advertisement" "$(ep1_chapters)" \
  'any(.chapters[]?; .advertisement == true)' "false"
assert_json "report: listed in admin recent_reports" "$(admin_analysis)" \
  'any(.recent_reports[]?; .kind == "ad" and .suppressed == true)' "true"
status=$(http_post_status "$REPORT_URL" -u "$AUTH_HEADER" -d '{"segment_id":"not-a-uuid"}')
assert_status "report: malformed id is rejected" "400" "$status"
status=$(http_post_status "$REPORT_URL" -d "{\"segment_id\":\"${AD_ID}\"}")
assert_status "report: requires auth" "401" "$status"

body=$(curl -sf -X DELETE -H 'Content-Type: application/json' "$REPORT_URL" -u "$AUTH_HEADER" \
  -d "{\"segment_id\":\"${AD_ID}\"}")
assert_json "report: withdrawn" "$body" '.reported' "false"
assert_json "report: ep1 ad no longer suppressed" "$(ad_state)" \
  '.reported_by_me or .suppressed' "false"
assert_json "report: ep1 chapters have the advertisement again" "$(ep1_chapters)" \
  'any(.chapters[]?; .advertisement == true)' "true"

# --- 12. A copy with other ads: the player's copy is aligned to the analysed one ---
# jingle-dai episode 1 is analysed as 170 s (an ad of its own at 60-80 s). The
# host then changes its ads (/dai/switch): the same URL now serves 175 s, without
# that ad and with another one at 100-125 s. The player's request carries its
# duration and the URL it plays (here the server's own URL for the episode).
FEED_DAI="${MOCK_FEED_HOST}/feed/jingle-dai"
ENC_DAI=$(enc "$FEED_DAI")
http_post_body "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${SEG_DEVICE}.json" \
  -u "$AUTH_HEADER" -d "{\"add\":[\"${FEED_DAI}\"],\"remove\":[]}" >/dev/null
status=$(http_post_status "${RPODDER_URL}/api/admin/feeds/update/single?url=${ENC_DAI}" -u "$AUTH_HEADER")
assert_status "copies: refresh jingle-dai" "200" "$status"
seg_wait "copies: jingle-dai indexed" 60 feed_indexed "$ENC_DAI" 3

DAI1=$(episode_url "$ENC_DAI" "Jingle DAI ep1"); DAI2=$(episode_url "$ENC_DAI" "Jingle DAI ep2")
DAI3=$(episode_url "$ENC_DAI" "Jingle DAI ep3")
dai_settled() {
  settled "$FEED_DAI" "$DAI1" "done" && settled "$FEED_DAI" "$DAI2" "done" \
    && settled "$FEED_DAI" "$DAI3" "done"
}
seg_wait "copies: jingle-dai analysed" 240 dai_settled

copy_segments_of() { # duration-ms copy-url
  http_body "${RPODDER_URL}/api/2/me/segments?podcast=${ENC_DAI}&episode=$(enc "$DAI1")&duration_ms=$1&copy_url=$(enc "$2")" -u "$AUTH_HEADER"
}
DAI_COPY_URL="${MOCK_FEED_HOST}/cdn/dai/1/a.wav"
body=$(segments_of "$FEED_DAI" "$DAI1")
assert_json "copies: analysed copy is 170 s" "$body" '.analysed_duration_ms' "170000"
assert_json "copies: no copy without a duration" "$body" '.copy' "null"

assert_json "copies: switch answers 175 s" "$(curl -sf "${MOCK_URL}/dai/switch")" \
  '.switched and .duration_ms == 175000' "true"
dai_copy_matched() {
  [ "$(copy_segments_of 175000 "$DAI_COPY_URL" | jq -r '.copy.status')" = "matched" ]
}
seg_wait "copies: copy of jingle-dai ep1 matched" 180 dai_copy_matched

body=$(copy_segments_of 175000 "$DAI_COPY_URL")
assert_json "copies: copy is 175 s" "$body" '.analysed_duration_ms' "175000"
assert_seg "copies: intro 0.2-12.2 s in the copy" "$body" intro 0.2 12.2
assert_seg "copies: ad 100-125 s only in the copy" "$body" ad 100 125
assert_seg "copies: outro 164.6-174.6 s in the copy" "$body" outro 164.6 174.6
assert_json "copies: the copy-only ad is not reportable" "$body" \
  'any(.segments[]?; .kind == "ad" and .reportable == false)' "true"

# The server's own URL served the copy: its ad joins the analysed copy's segments.
dai_primary_slot() { has_seg "$(segments_of "$FEED_DAI" "$DAI1")" ad 60 80; }
seg_wait "copies: ad 60-80 s joins the analysed copy" 60 dai_primary_slot
body=$(segments_of "$FEED_DAI" "$DAI1")
assert_seg "copies: analysed copy has the ad at 60-80 s" "$body" ad 60 80
assert_json "copies: analysed copy stays 170 s" "$body" '.analysed_duration_ms' "170000"
curl -sf "${MOCK_URL}/reset" >/dev/null

# --- 13. Purge a: its analysis is gone ---
body=$(http_post_body "${RPODDER_URL}/api/admin/analysis/purge?podcast=${ENC_A}" -u "$AUTH_HEADER")
assert_json "purge a: purged >= 4" "$body" '.purged >= 4' "true"
assert_json "purge a: ep4 has no segments" "$(segments_of "$FEED_A" "$A4")" '.segments | length' "0"
