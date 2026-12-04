{{/*
rpodder.isSet: "true" when an env value is a non-empty string, or a map with
a valueFrom key (a Secret or ConfigMap reference); "" otherwise.
*/}}
{{- define "rpodder.isSet" -}}
  {{- if kindIs "string" . -}}
    {{- if ne . "" -}}true{{- end -}}
  {{- else if kindIs "map" . -}}
    {{- if hasKey . "valueFrom" -}}true{{- end -}}
  {{- end -}}
{{- end -}}

{{/*
rpodder.isEnabled: "true" when a persistence item renders, with the same rule
as bjw-s common: a map whose enabled key is absent or truthy.
*/}}
{{- define "rpodder.isEnabled" -}}
  {{- if kindIs "map" . -}}
    {{- if or (not (hasKey . "enabled")) (get . "enabled") -}}true{{- end -}}
  {{- end -}}
{{- end -}}

{{/*
rpodder.validate: stop the render with a clear message when the values would
start a pod that loses data or cannot reach its cache.
*/}}
{{- define "rpodder.validate" -}}
  {{- $controllers := .Values.controllers | default dict -}}
  {{- $main := dig "rpodder" "containers" "main" (dict) $controllers | default dict -}}
  {{- $rawEnv := get $main "env" | default dict -}}

  {{- /* Read env given as a list (bjw-s accepts both forms) as a map */ -}}
  {{- $env := dict -}}
  {{- if kindIs "map" $rawEnv -}}
    {{- $env = $rawEnv -}}
  {{- else if kindIs "slice" $rawEnv -}}
    {{- range $rawEnv -}}
      {{- if and (kindIs "map" .) (hasKey . "name") -}}
        {{- if hasKey . "value" -}}
          {{- $_ := set $env .name .value -}}
        {{- else if hasKey . "valueFrom" -}}
          {{- $_ := set $env .name (dict "valueFrom" .valueFrom) -}}
        {{- end -}}
      {{- end -}}
    {{- end -}}
  {{- end -}}

  {{- $persistence := .Values.persistence | default dict -}}
  {{- $cache := get $persistence "cache" | default dict -}}
  {{- $dataEnabled := include "rpodder.isEnabled" (get $persistence "data") -}}
  {{- $cacheEnabled := include "rpodder.isEnabled" (get $persistence "cache") -}}

  {{- $url := get $env "RPODDER_DATABASE_URL" -}}
  {{- $backend := "off" -}}
  {{- $rawBackend := get $env "RPODDER_CACHE_BACKEND" -}}
  {{- if kindIs "string" $rawBackend -}}
    {{- $backend = $rawBackend | trim | lower -}}
  {{- end -}}

  {{- /* Rule 1: the 0.1.0 chart mounted the data volume at /data */ -}}
  {{- if kindIs "string" $url -}}
    {{- if regexMatch "^sqlite:(//)?/data/" $url -}}
      {{- fail "RPODDER_DATABASE_URL points under /data, but the data volume now mounts at /app/data: use sqlite:///app/data/rpodder.db (the PVC itself is unchanged)" -}}
    {{- end -}}
  {{- end -}}

  {{- /* Rule 2: SQLite without the data volume loses the database on restart */ -}}
  {{- if kindIs "string" $url -}}
    {{- if and (hasPrefix "sqlite:" $url) (not $dataEnabled) -}}
      {{- fail "SQLite needs persistence.data.enabled=true, or the database is lost on restart" -}}
    {{- end -}}
  {{- end -}}

  {{- /* Rule 3: the disk cache needs its own persistent volume */ -}}
  {{- if eq $backend "disk" -}}
    {{- $cacheType := get $cache "type" | default "persistentVolumeClaim" -}}
    {{- $persistent := or (eq $cacheType "persistentVolumeClaim") (not (empty (get $cache "existingClaim"))) -}}
    {{- if not (and $cacheEnabled $persistent) -}}
      {{- fail "RPODDER_CACHE_BACKEND=disk needs persistence.cache.enabled=true with a persistentVolumeClaim or existingClaim" -}}
    {{- end -}}
  {{- end -}}

  {{- /* Rule 4: a cache volume with no cache backend to use it */ -}}
  {{- if and $cacheEnabled (not (has $backend (list "disk" "s3"))) -}}
    {{- fail "persistence.cache is enabled but RPODDER_CACHE_BACKEND is not disk or s3" -}}
  {{- end -}}

  {{- if eq $backend "s3" -}}
    {{- /* Rule 5: S3 needs an endpoint and a bucket */ -}}
    {{- range $key := list "RPODDER_CACHE_S3_ENDPOINT" "RPODDER_CACHE_S3_BUCKET" -}}
      {{- if not (include "rpodder.isSet" (get $env $key)) -}}
        {{- fail (printf "RPODDER_CACHE_BACKEND=s3 needs %s" $key) -}}
      {{- end -}}
    {{- end -}}

    {{- /* Rule 6: S3 needs its keys, from env or from envFrom */ -}}
    {{- $hasKeys := and (include "rpodder.isSet" (get $env "RPODDER_CACHE_S3_ACCESS_KEY")) (include "rpodder.isSet" (get $env "RPODDER_CACHE_S3_SECRET_KEY")) -}}
    {{- if and (not $hasKeys) (empty (get $main "envFrom")) -}}
      {{- fail "RPODDER_CACHE_BACKEND=s3 needs RPODDER_CACHE_S3_ACCESS_KEY and RPODDER_CACHE_S3_SECRET_KEY (env with valueFrom.secretKeyRef, or envFrom)" -}}
    {{- end -}}
  {{- end -}}

  {{- /* Rule 7: the plugins volume mounts at /app/data/providers only */ -}}
  {{- if include "rpodder.isEnabled" (get $persistence "plugins") -}}
    {{- $dir := get $env "RPODDER_PROVIDERS_DIR" -}}
    {{- if and (kindIs "string" $dir) (ne $dir "") (ne (trimSuffix "/" $dir) "/app/data/providers") -}}
      {{- fail "persistence.plugins mounts at /app/data/providers: set RPODDER_PROVIDERS_DIR to /app/data/providers (or remove it)" -}}
    {{- end -}}
  {{- end -}}
{{- end -}}
