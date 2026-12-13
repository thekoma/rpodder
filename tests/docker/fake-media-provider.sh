#!/bin/sh
# Test provider plugin that fetches its own audio: answers rpodder's protocol
# with canned JSON, resolves https://fake.test/<id>, and writes a fixed file
# for `media`. The dest is a plain absolute path under the cache dir.
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  method=$(printf '%s' "$line" | sed -n 's/.*"method":"\([a-z]*\)".*/\1/p')
  podcast=$(printf '%s' "$line" | sed -n 's/.*"podcast":"\([^"]*\)".*/\1/p')
  [ -z "$id" ] && continue
  case "$method" in
    describe) result='{"id":"fake-media","name":"Fake media (sh)","version":"1.0.0","contract":1,"config_version":1,"config":[],"media":true,"sources":["fake.test"]}' ;;
    check) result='{}' ;;
    podcasts) result='[]' ;;
    resolve)
      page=$(printf '%s' "$line" | sed -n 's/.*"url":"https:\/\/fake\.test\/\([A-Za-z0-9_-][A-Za-z0-9_-]*\)".*/\1/p')
      if [ -z "$page" ]; then
        printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32000,"message":"not a fake page","data":{"kind":"bad_request"}}}\n' "$id"
        continue
      fi
      result="{\"id\":\"${page}\",\"title\":\"Fake ${page}\"}" ;;
    episodes) result="[{\"id\":\"${podcast}-e1\",\"title\":\"Episode 1\",\"released\":\"2026-01-01T06:00:00Z\",\"mimetype\":\"audio/wav\"}]" ;;
    media)
      dest=$(printf '%s' "$line" | sed -n 's/.*"dest":"\([^"]*\)".*/\1/p')
      printf 'RIFF fake media payload' > "$dest"
      size=$(wc -c < "$dest" | tr -d ' ')
      result="{\"kind\":\"file\",\"mime\":\"audio/wav\",\"size\":${size}}" ;;
    *) printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"method not found"}}\n' "$id"; continue ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
