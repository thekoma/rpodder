# rpodder Helm chart

Deploys [rpodder](https://github.com/thekoma/rpodder) on Kubernetes. Built on the
[bjw-s common library](https://bjw-s-labs.github.io/helm-charts/docs/common-library/),
so every [app-template](https://bjw-s-labs.github.io/helm-charts/docs/app-template/)
value is available for customization.

## Install

```bash
helm dependency build deploy/helm/rpodder
helm install rpodder deploy/helm/rpodder \
  --set ingress.main.enabled=true \
  --set ingress.main.hosts[0].host=podcasts.example.com
```

Create the first (admin) user:

```bash
kubectl exec deploy/rpodder -- rpodder user create <name> <password> --admin
```

## Defaults

- SQLite on a 2 Gi `PersistentVolumeClaim` (`persistence.data`) mounted at `/app/data`.
- Episode cache off. Its volume (`persistence.cache`, 25 Gi, mounted at
  `/app/data/cache`) is off too.
- One pod (`replicas: 1`, `strategy: Recreate`), with `fsGroup: 1000` (the image's
  `rpodder` user), so a rollout never overlaps two pods. Keep both: with
  [provider plugins](https://github.com/thekoma/rpodder/blob/main/docs/src/admin-guide/providers.md),
  rpodder needs one process per database.
- Service on port `3005`; ingress disabled by default.
- Liveness/readiness/startup probes against `/health`.
- Installed provider plugins on the data volume, or on `persistence.plugins` when the data volume is off (`RPODDER_PROVIDERS_DIR=/app/data/providers`).
  Their own volume (`persistence.plugins`, 1 Gi, mounted at `/app/data/providers`) is off.

## Turning features on

Each feature's values live in [`ci/`](ci/). The Status page in the web UI shows
the same files, under **How to turn it on → Helm**.

| File | Turns on |
|------|----------|
| `ci/cache-disk-values.yaml` | The episode cache on its own disk volume |
| `ci/cache-s3-values.yaml` | The episode cache in an S3 bucket, with PostgreSQL |
| `ci/sso-values.yaml` | Single sign-on (OIDC) |
| `ci/email-values.yaml` | Email (SMTP) |
| `ci/podcast-index-values.yaml` | Podcast Index search |
| `ci/metrics-values.yaml` | Prometheus metrics on port 9091 |
| `ci/plugins-values.yaml` | Provider plugins: the public base URL (the plugins stay on the data volume) |
| `ci/plugins-volume-values.yaml` | Nothing to copy: CI renders the plugins volume with PostgreSQL and no data volume |
| `ci/sqlite-values.yaml` | Nothing: the defaults |

Secrets always come from a Secret you manage, through `valueFrom.secretKeyRef`.
You can also load a whole Secret of `RPODDER_*` keys with
`controllers.rpodder.containers.main.envFrom`. The files hold no secret values.

## Checks

The chart refuses to render when the values would lose data or leave the cache
or the plugins without storage:

1. `RPODDER_DATABASE_URL` points under `/data` (see "Upgrading from 0.1.0").
2. SQLite without `persistence.data.enabled=true`.
3. `RPODDER_CACHE_BACKEND=disk` without `persistence.cache` as a
   `persistentVolumeClaim` or `existingClaim`.
4. `persistence.cache` enabled, but `RPODDER_CACHE_BACKEND` is not `disk` or `s3`.
5. `RPODDER_CACHE_BACKEND=s3` without `RPODDER_CACHE_S3_ENDPOINT` or
   `RPODDER_CACHE_S3_BUCKET`.
6. `RPODDER_CACHE_BACKEND=s3` without both S3 keys, and no `envFrom`.
7. `persistence.plugins` enabled while `RPODDER_PROVIDERS_DIR` names another path.

The checks read `controllers.rpodder.containers.main.env`. Rules 1 and 2 cannot
see a database URL that comes from a Secret (`valueFrom` or `envFrom`), so they
stay silent then. Set `RPODDER_CACHE_BACKEND` as a plain value: rules 3 to 6
need it.

## PostgreSQL

Take the URL from a Secret and drop the data volume:

```yaml
controllers:
  rpodder:
    containers:
      main:
        env:
          RPODDER_DATABASE_URL:
            valueFrom:
              secretKeyRef: { name: rpodder-db, key: url }
persistence:
  data:
    enabled: false
```

Without the data volume, provider plugins installed from GitHub are lost at
every restart. If you install any, keep it enabled (with PostgreSQL it then
holds only `/app/data/providers`), or turn on `persistence.plugins`, a volume
of their own at the same path.

## Upgrading from 0.2.0

Nothing to do: `persistence.plugins` is new and off. With the data volume on,
your plugins already live on it. Turning `persistence.plugins` on later mounts
an empty volume over `/app/data/providers` and hides them: Status then shows
them as Not loaded. Install them again from Server settings, or copy the
directory onto the new volume first.

## Upgrading from 0.1.0

Chart 0.2.0 mounts the data volume at `/app/data` instead of `/data`. The
PersistentVolumeClaim is the same one, with the same name.

The 0.1.0 chart set `RPODDER_DATABASE_URL: sqlite:///data/rpodder.db` in its own
`values.yaml`.

- If you never set the URL yourself, 0.2.0's default
  `sqlite:///app/data/rpodder.db` points at the same file on the same PVC, now
  mounted at `/app/data`. Nothing to do.
- If your values file sets the `/data` URL (copied from 0.1.0), rule 1 stops the
  upgrade. Change it to `sqlite:///app/data/rpodder.db`. The PVC stays.

Rules 1 and 2 cannot see a URL that comes from a Secret. If yours does and points
under `/data`, change it before you upgrade.

The data volume's claim name is pinned to the release name, as in 0.1.0, so
turning on the cache volume later does not rename it.

## SSO / extra config

Any `RPODDER_*` setting works as a container env var — see the
[project README](https://github.com/thekoma/rpodder#configuration).
