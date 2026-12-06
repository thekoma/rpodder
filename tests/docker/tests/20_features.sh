# Server status (docs/specs/server-status-settings.md, "Docker E2E"): the
# feature list for admins only, a Test that has none, the cache Test, the
# analysis daily cap through the usage query, and the badge count on /api/2/me.
#
# Requires RPODDER_CACHE_BACKEND=disk (set by run-integration.sh) for the
# cache steps, and the default build with RPODDER_AUDIO_ANALYSIS_ENABLED unset
# for the analysis step; each skips otherwise.

FT_API="${RPODDER_URL}/api/admin/features"
FT_USER="e2e-features"
FT_PASS="features-pass"
FT_AUTH="${FT_USER}:${FT_PASS}"

ft_list() { http_body "$FT_API" -u "$AUTH_HEADER"; }
ft_settings() { # body
  http_put_status "${RPODDER_URL}/api/admin/settings" -u "$AUTH_HEADER" -d "$1"
}
# The disk cache is on, read from /api/admin/cache rather than from the
# feature list under test.
ft_cache_backend=$(http_body "${RPODDER_URL}/api/admin/cache" -u "$AUTH_HEADER" | jq -r '.backend')

# --- 1. The admin's list: 10 features, the disk cache on, no plugin enabled ---
status=$(http_status "$FT_API" -u "$AUTH_HEADER")
assert_status "features: admin GET" "200" "$status"
body=$(ft_list)
assert_json "features: 10 features" "$body" '.features | length' "10"
# The default build has Il Post built in, and run-integration.sh mounts the
# shell plugin; 20_providers.sh enables it later, from empty volumes.
FT_PLUGINS='[.features[] | select(.id == "plugins")] | first'
assert_json "features: plugins are configured" "$body" "$FT_PLUGINS | .configured" "true"
assert_json "features: plugins are off" "$body" "$FT_PLUGINS | .state" "off"
assert_json "features: plugins installed, none enabled" "$body" \
  "$FT_PLUGINS | .reason | startswith(\"Installed, none enabled\")" "true"
if [ "$ft_cache_backend" = "disk" ]; then
  # A nearly full runner disk gives attention.
  assert_json "features: disk cache is on or attention" "$body" \
    '[.features[] | select(.id == "cache") | .state] | first | (. == "on" or . == "attention")' "true"
else
  skip "features: disk cache is on or attention" "disk cache not active (backend '${ft_cache_backend}')"
fi

# --- 2. A non-admin gets 403 (on a re-run reset its password instead) ---
status=$(http_post_status "${RPODDER_URL}/api/admin/users" -u "$AUTH_HEADER" \
  -d "{\"username\":\"${FT_USER}\",\"password\":\"${FT_PASS}\"}")
if [ "$status" = "409" ]; then
  http_post_status "${RPODDER_URL}/api/admin/users/${FT_USER}/password" -u "$AUTH_HEADER" \
    -d "{\"password\":\"${FT_PASS}\"}" >/dev/null
  http_post_status "${RPODDER_URL}/api/admin/users/${FT_USER}/activate" -u "$AUTH_HEADER" >/dev/null
fi
assert_status "features: non-admin GET is forbidden" "403" "$(http_status "$FT_API" -u "$FT_AUTH")"

# --- 3. A feature without a Test ---
status=$(http_post_status "${FT_API}/registration/test" -u "$AUTH_HEADER")
assert_status "features: registration has no Test" "404" "$status"

# --- 4. The cache Test passes and shows on the next GET ---
if [ "$ft_cache_backend" = "disk" ]; then
  body=$(http_post_body "${FT_API}/cache/test" -u "$AUTH_HEADER")
  assert_json "features: cache Test is ok" "$body" '.outcome' "ok"
  assert_json "features: next GET shows the cache Test" "$(ft_list)" \
    '.features[] | select(.id == "cache") | .test.last.outcome' "ok"
else
  skip "features: cache Test" "disk cache not active (backend '${ft_cache_backend}')"
fi

# --- 5. The analysis daily cap, read through the usage query ---
ft_analysis() { ft_list | jq -c '.features[] | select(.id == "analysis")'; }
analysis=$(ft_analysis)
if [ "$(echo "$analysis" | jq -r '.in_build and .configured')" != "true" ]; then
  skip "features: analysis daily cap" "analysis not in the build or switched off"
else
  assert_status "features: PUT analysis daily_mb 1" "200" "$(ft_settings '{"analysis":{"daily_mb":1}}')"
  status=$(http_status "$FT_API" -u "$AUTH_HEADER")
  assert_status "features: GET after the cap" "200" "$status"
  analysis=$(ft_analysis)
  assert_json "features: analysis is on or attention under a cap" "$analysis" \
    '.state == "on" or .state == "attention"' "true"
  # Only written when the usage query succeeded (PostgreSQL on that profile).
  assert_json "features: analysis reason reads today's usage" "$analysis" \
    '.reason | contains("of 1 MB today")' "true"
  # No `return` before this: the scripts after this one find no cap.
  assert_status "features: reset analysis daily_mb" "200" "$(ft_settings '{"analysis":{"daily_mb":null}}')"
fi

# --- 6. The admin's badge count ---
assert_json "features: admin /api/2/me has a number in attention" \
  "$(http_body "${RPODDER_URL}/api/2/me" -u "$AUTH_HEADER")" '.attention | type' "number"

# --- 7. Cleanup ---
status=$(http_status -X DELETE "${RPODDER_URL}/api/admin/users/${FT_USER}" -u "$AUTH_HEADER")
assert_status "features: delete the non-admin" "200" "$status"
