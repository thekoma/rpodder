# Episode page API — episode.json reports `media`, `link` and the primary URL;
# History rows carry the episode's primary URL (docs/specs/episode-details.md).
#
# Requires mock-rss service in docker-compose (profile: test).

MOCK_URL="${MOCK_URL:-http://host.docker.internal:8888}"
MOCK_FEED_HOST="${MOCK_FEED_HOST:-http://mock-rss:8888}"
# Base URL mock-rss writes into /feed/player enclosures (its MOCK_PUBLIC_URL default)
MOCK_PUBLIC="http://host.docker.internal:8888"
PLAYER_FEED="${MOCK_FEED_HOST}/feed/player"
DEVICE="e2e-phone"

if ! curl -sf "${MOCK_URL}/stats" >/dev/null 2>&1; then
  skip "episode page tests" "mock RSS server not running on ${MOCK_URL}"
  return 0
fi

FEED_ENCODED=$(echo -n "$PLAYER_FEED" | jq -sRr @uri)

# --- Subscribe (idempotent when 09 ran first) and wait for the three items ---
http_post_body "${RPODDER_URL}/api/2/subscriptions/${RPODDER_USER}/${DEVICE}.json" \
  -u "$AUTH_HEADER" -d "{\"add\":[\"${PLAYER_FEED}\"],\"remove\":[]}" >/dev/null
page_episodes() {
  http_body "${RPODDER_URL}/api/2/data/podcast/episodes.json?url=${FEED_ENCODED}" -u "$AUTH_HEADER"
}
page_episodes_ready() {
  [ "$(page_episodes | jq '[.episodes[] | select((.title | startswith("Player ep")) and .url != null)] | length' 2>/dev/null)" = "3" ]
}
wait_until "episode page: player feed episodes indexed" page_episodes_ready

body=$(page_episodes)
EP1=$(echo "$body" | jq -r '.episodes[] | select(.title == "Player ep1") | .url')
EP3=$(echo "$body" | jq -r '.episodes[] | select(.title == "Player ep3") | .url')
assert_json "episode page: ep1 is the WAV enclosure" "$body" \
  '.episodes[] | select(.title == "Player ep1") | .url' "${MOCK_PUBLIC}/media/tone.wav"
assert_json "episode page: ep3 is its web page" "$body" \
  '.episodes[] | select(.title == "Player ep3") | .url' "${MOCK_PUBLIC}/page/ep3"

episode_json() { # episode URL
  local enc
  enc=$(echo -n "$1" | jq -sRr @uri)
  http_body "${RPODDER_URL}/api/2/data/episode.json?podcast=${FEED_ENCODED}&url=${enc}" -u "$AUTH_HEADER"
}

# --- episode.json: media, link, primary URL ---
ep1=$(episode_json "$EP1")
assert_json "episode.json: ep1 is media" "$ep1" '.media' "true"
assert_json "episode.json: ep1 url is the primary URL" "$ep1" '.url' "$EP1"

ep3=$(episode_json "$EP3")
assert_json "episode.json: ep3 is not media" "$ep3" '.media' "false"
assert_json "episode.json: ep3 link is its page" "$ep3" '.link' "$EP3"

# The normalised fallback finds the spelling with a trailing slash, and answers
# with the primary URL rather than the spelling sent.
slash_enc=$(echo -n "${EP1}/" | jq -sRr @uri)
assert_status "episode.json: trailing slash still found" "200" \
  "$(http_status "${RPODDER_URL}/api/2/data/episode.json?podcast=${FEED_ENCODED}&url=${slash_enc}" -u "$AUTH_HEADER")"
assert_json "episode.json: trailing slash answers the primary URL" "$(episode_json "${EP1}/")" '.url' "$EP1"

# --- History: the row carries the episode's primary URL ---
assert_status "history: play action stored" "200" \
  "$(http_post_status "${RPODDER_URL}/api/2/episodes/${RPODDER_USER}.json" -u "$AUTH_HEADER" \
    -d "{\"actions\":[{\"podcast\":\"${PLAYER_FEED}\",\"episode\":\"${EP1}\",\"action\":\"play\",\"position\":5,\"started\":0,\"total\":180}]}")"

history=$(http_body "${RPODDER_URL}/api/2/history/${RPODDER_USER}.json" -u "$AUTH_HEADER")
# A select rather than .[0], so actions from earlier test files cannot break it.
row=$(echo "$history" | jq --arg u "$EP1" '[.[] | select(.episode_url == $u)][0]')
assert_json "history: row with the ep1 URL exists" "$row" 'type' "object"
assert_json "history: row podcast is the player feed" "$row" '.podcast_url' "$PLAYER_FEED"
assert_json "history: row title" "$row" '.episode_title' "Player ep1"
