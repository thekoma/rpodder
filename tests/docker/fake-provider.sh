#!/bin/sh
# Test provider plugin: answers rpodder's protocol with canned JSON.
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  method=$(printf '%s' "$line" | sed -n 's/.*"method":"\([a-z]*\)".*/\1/p')
  podcast=$(printf '%s' "$line" | sed -n 's/.*"podcast":"\([^"]*\)".*/\1/p')
  [ -z "$id" ] && continue
  case "$method" in
    describe) result='{"id":"fake-sh","name":"Fake (sh)","version":"1.0.0","contract":1,"config_version":1,"icon":"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==","config":[{"key":"token","label":"Token","kind":"secret","required":true}]}' ;;
    check) result='{}' ;;
    podcasts) result='[{"id":"s1","title":"Shell One"},{"id":"s2","title":"Shell Two"}]' ;;
    episodes) result="[{\"id\":\"${podcast}-e2\",\"title\":\"Episode 2\",\"released\":\"2026-01-02T06:00:00Z\",\"media\":\"http://mock-rss:8888/media/tone-${podcast}-e2.wav\"},{\"id\":\"${podcast}-e1\",\"title\":\"Episode 1\",\"released\":\"2026-01-01T06:00:00Z\",\"media\":\"http://mock-rss:8888/media/tone-${podcast}-e1.wav\"}]" ;;
    *) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"method not found"}}\n' "$id"; continue ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
