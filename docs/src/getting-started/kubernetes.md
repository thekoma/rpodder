# Kubernetes (Helm)

There are two ways to run rpodder on Kubernetes:

1. **The packaged `rpodder` chart** (recommended) — a ready-made chart in the repo.
2. **Custom `app-template` values** (advanced) — full control, e.g. bundling PostgreSQL as a sidecar.

[TrueCharts](https://truecharts.org) support is being explored (see below).

## The rpodder chart (recommended)

The repo ships a self-managed chart at
[`deploy/helm/rpodder/`](https://github.com/thekoma/rpodder/tree/main/deploy/helm/rpodder),
built on the [bjw-s common library](https://bjw-s-labs.github.io/helm-charts). It
defaults to SQLite on a PersistentVolumeClaim and works on **Kubernetes 1.23+** with **Helm 3**.

```bash
git clone https://github.com/thekoma/rpodder.git
helm dependency build rpodder/deploy/helm/rpodder
helm install rpodder rpodder/deploy/helm/rpodder \
  --namespace rpodder --create-namespace \
  --set ingress.main.enabled=true \
  --set 'ingress.main.hosts[0].host=podcasts.example.com'
```

Create the first admin user:

```bash
kubectl exec -n rpodder deploy/rpodder -- rpodder user create <name> <password> --admin
```

Any `RPODDER_*` setting works as a container env var, under
`controllers.rpodder.containers.main.env`. See the
[chart README](https://github.com/thekoma/rpodder/tree/main/deploy/helm/rpodder).

### Persistence per feature

The chart has one volume for each feature that keeps files. All mount under
`/app/data`, the image's data directory.

| Value | Default | Mounted at | Holds |
|-------|---------|------------|-------|
| `persistence.data` | on, 2 Gi | `/app/data` | The SQLite database, and the installed provider plugins unless `persistence.plugins` is on |
| `persistence.cache` | off, 25 Gi | `/app/data/cache` | The episode cache (`RPODDER_CACHE_BACKEND=disk`) |
| `persistence.plugins` | off, 1 Gi | `/app/data/providers` | Installed provider plugins, when the data volume is off |

- With PostgreSQL, turn `persistence.data` off. If you install provider plugins
  from GitHub, turn `persistence.plugins` on instead.
- Turn `persistence.plugins` on only when the data volume is off: over the data
  volume it mounts an empty volume on the plugins already installed there.
- Size the cache volume to `RPODDER_CACHE_MAX_GB` plus 5 Gi: the 2 GB low-space
  margin and 3 GB of headroom. See [Episode cache](../admin-guide/episode-cache.md#sizing-the-volume).
- With the S3 cache backend, make the cache volume an `emptyDir`
  (`type: emptyDir`). It holds only downloads in progress.
- The deployment uses `strategy: Recreate`: the volumes are ReadWriteOnce, so an
  upgrade stops the old pod before the new one starts.
- `fsGroup: 1000` makes new volumes writable by the image's `rpodder` user.

The **Status** page in the web UI shows a values file for each feature, under
**How to turn it on → Helm**. The same files are in
[`deploy/helm/rpodder/ci/`](https://github.com/thekoma/rpodder/tree/main/deploy/helm/rpodder/ci).
For example, the disk cache:

```yaml
controllers:
  rpodder:
    containers:
      main:
        env:
          RPODDER_CACHE_BACKEND: disk
          RPODDER_CACHE_MAX_GB: "20"
persistence:
  cache:
    enabled: true
    size: 25Gi
```

### Checks at install time

The chart stops `helm install` and `helm upgrade` with a message when the values
would lose data or leave the cache or the plugins without storage:

- `RPODDER_DATABASE_URL` points under `/data`, where chart 0.1.0 mounted the volume
  (see [Upgrading from chart 0.1.0](#upgrading-from-chart-010));
- SQLite without `persistence.data`;
- `RPODDER_CACHE_BACKEND=disk` without a persistent cache volume;
- a cache volume, but no `disk` or `s3` backend;
- the S3 backend without its endpoint, bucket or keys;
- `persistence.plugins` on while `RPODDER_PROVIDERS_DIR` names another path.

The checks read `controllers.rpodder.containers.main.env`. A database URL that
comes from a Secret is not checked. Set `RPODDER_CACHE_BACKEND` there as a plain
value: the chart needs it to check the volumes.

### PostgreSQL

Take the database URL from a Secret and turn the data volume off:

```bash
kubectl create secret generic rpodder-db -n rpodder \
  --from-literal=url='postgres://rpodder:change-me@my-postgres:5432/rpodder'
```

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

### Secrets

Keep passwords and keys out of your values file. Put them in a Secret, then use
one of these:

- One key at a time, with `valueFrom.secretKeyRef`. The Status page snippets do this.

    ```yaml
    RPODDER_SMTP_PASSWORD:
      valueFrom:
        secretKeyRef: { name: rpodder-smtp, key: password }
    ```

- A whole Secret of `RPODDER_*` keys, with `envFrom`:

    ```yaml
    controllers:
      rpodder:
        containers:
          main:
            envFrom:
              - secretRef: { name: rpodder-secrets }
    ```

The chart can also create the Secret from `secrets.main.stringData`, but then
the values sit in your values file.

### Upgrading from chart 0.1.0

Chart 0.2.0 mounts the data volume at `/app/data` instead of `/data`. The
PersistentVolumeClaim is the same one, with the same name.

- If you never set `RPODDER_DATABASE_URL`, the new default
  `sqlite:///app/data/rpodder.db` is the same file on the same volume. Nothing to do.
- If your values file sets `sqlite:///data/rpodder.db` (copied from 0.1.0), the
  upgrade stops with a message. Change it to `sqlite:///app/data/rpodder.db`. The
  data stays where it is.

The chart runs one pod (`replicas: 1`, `strategy: Recreate`), so a rollout stops the old pod before it starts the new one. Keep both values: with [provider plugins](../admin-guide/providers.md), rpodder needs one process per database, and two pods would sync and log in to each service twice. The chart also keeps installed provider plugins on the data volume (`RPODDER_PROVIDERS_DIR=/app/data/providers`). With the data volume disabled, as in the PostgreSQL example above, turn `persistence.plugins` on, or plugins installed from GitHub are lost at every restart.

## TrueCharts

We're looking into [TrueCharts](https://truecharts.org) support. Once we've
carefully gone through their contribution guidelines, we may add rpodder to the
catalog. Until then, use the app-template chart described above.

## Advanced: custom app-template values

The rest of this guide deploys rpodder directly with the
[bjw-s app-template](https://bjw-s-labs.github.io/helm-charts/docs/app-template/)
chart and inline values. This gives full control — the example below bundles
PostgreSQL as a sidecar controller, so no external database operator is required.

## Prerequisites

- Kubernetes cluster (1.27+)
- Helm 3
- An Ingress controller or Gateway API implementation (the example uses [Gateway API](https://gateway-api.sigs.k8s.io/))

## Add the Helm repository

```bash
helm repo add bjw-s https://bjw-s-labs.github.io/helm-charts
helm repo update
```

## Values file

Create a `values.yaml`:

```yaml
controllers:
  # ---------------------------------------------------------------------------
  # rpodder application
  # ---------------------------------------------------------------------------
  main:
    # One rpodder per database (provider plugins); Recreate stops the old pod
    # before the new one starts.
    replicas: 1
    strategy: Recreate

    pod:
      securityContext:
        runAsUser: 1000
        runAsGroup: 1000
        fsGroup: 1000
        runAsNonRoot: true

    containers:
      main:
        image:
          repository: ghcr.io/thekoma/rpodder
          tag: latest
          pullPolicy: Always

        env:
          RPODDER_DATABASE_URL: postgres://rpodder:rpodder@rpodder-postgres:5432/rpodder
          RPODDER_BASE_URL: https://rpodder.example.com
          RPODDER_METRICS_ENABLED: "true"
          RPODDER_METRICS_PORT: "9091"
          # RPODDER_OAUTH_ISSUER_URL: https://sso.example.com/application/o/rpodder/
          # RPODDER_OAUTH_ADMIN_GROUP: admins
          # RPODDER_OAUTH_PROVIDER_NAME: Authentik

        # Uncomment to load secrets from a Kubernetes Secret
        # envFrom:
        #   - secretRef:
        #       name: rpodder-secrets

        securityContext:
          runAsUser: 1000
          runAsGroup: 1000
          runAsNonRoot: true
          allowPrivilegeEscalation: false
          readOnlyRootFilesystem: true
          capabilities:
            drop: ["ALL"]

        resources:
          requests:
            cpu: 100m
            memory: 128Mi
          limits:
            cpu: 500m
            memory: 512Mi

        probes:
          liveness:
            enabled: true
            custom: true
            spec:
              httpGet:
                path: /health
                port: &port 3005
              initialDelaySeconds: 5
              periodSeconds: 30
          readiness:
            enabled: true
            custom: true
            spec:
              httpGet:
                path: /health
                port: *port
              initialDelaySeconds: 5
              periodSeconds: 10

  # ---------------------------------------------------------------------------
  # PostgreSQL
  # ---------------------------------------------------------------------------
  postgres:
    type: statefulset
    replicas: 1
    strategy: RollingUpdate

    statefulset:
      volumeClaimTemplates:
        - name: data
          accessMode: ReadWriteOnce
          size: 5Gi
          globalMounts:
            - path: /var/lib/postgresql/data
              subPath: pgdata

    pod:
      securityContext:
        runAsUser: 999
        runAsGroup: 999
        fsGroup: 999
        runAsNonRoot: true

    containers:
      main:
        image:
          repository: postgres
          tag: "17-alpine"

        env:
          POSTGRES_USER: rpodder
          POSTGRES_PASSWORD: rpodder    # Use a Secret in production!
          POSTGRES_DB: rpodder
          PGDATA: /var/lib/postgresql/data/pgdata

        securityContext:
          runAsUser: 999
          runAsGroup: 999
          runAsNonRoot: true
          allowPrivilegeEscalation: false
          capabilities:
            drop: ["ALL"]

        resources:
          requests:
            cpu: 100m
            memory: 256Mi
          limits:
            cpu: 500m
            memory: 512Mi

        probes:
          liveness:
            enabled: true
            custom: true
            spec:
              exec:
                command: ["pg_isready", "-U", "rpodder"]
              initialDelaySeconds: 10
              periodSeconds: 30
          readiness:
            enabled: true
            custom: true
            spec:
              exec:
                command: ["pg_isready", "-U", "rpodder"]
              initialDelaySeconds: 5
              periodSeconds: 10

# ---------------------------------------------------------------------------
# Services
# ---------------------------------------------------------------------------
service:
  main:
    controller: main
    ports:
      http:
        port: 3005

  metrics:
    controller: main
    ports:
      metrics:
        port: 9091

  postgres:
    controller: postgres
    ports:
      postgres:
        port: 5432

# ---------------------------------------------------------------------------
# Ingress / Gateway API
# ---------------------------------------------------------------------------

# Option A: Gateway API (HTTPRoute)
route:
  main:
    hostnames:
      - rpodder.example.com
    parentRefs:
      - name: my-gateway
        namespace: gateway-system
    rules:
      - backendRefs:
          - kind: Service
            port: 3005
        matches:
          - path:
              type: PathPrefix
              value: /

# Option B: Traditional Ingress (uncomment and remove the route section above)
# ingress:
#   main:
#     className: nginx
#     hosts:
#       - host: rpodder.example.com
#         paths:
#           - path: /
#             pathType: Prefix
#             service:
#               identifier: main
#               port: http
#     tls:
#       - hosts:
#           - rpodder.example.com
#         secretName: rpodder-tls
```

!!! note "Provider plugins"
    Run one rpodder pod per database, as above. With `readOnlyRootFilesystem: true` and no volume, the default providers directory (`/app/data/providers`) is read-only, so plugins can't be installed from GitHub; the built-in Il Post plugin still works. To install plugins, mount a persistent volume and set `RPODDER_PROVIDERS_DIR` to a directory on it, as the SQLite mode below does. See [Provider plugins](../admin-guide/providers.md#the-providers-directory).

## Prometheus monitoring

rpodder exposes metrics on a separate port (9091) that is **not** routed through the ingress. The `metrics` Service above makes it reachable only inside the cluster.

### ServiceMonitor (Prometheus Operator)

If you use the [Prometheus Operator](https://prometheus-operator.dev/) (kube-prometheus-stack), add a `ServiceMonitor` to scrape rpodder's business and process metrics:

```yaml
apiVersion: monitoring.coreos.com/v1
kind: ServiceMonitor
metadata:
  name: rpodder
  namespace: rpodder
  labels:
    release: kube-prometheus-stack  # must match your Prometheus Operator selector
spec:
  selector:
    matchLabels:
      app.kubernetes.io/name: rpodder
      app.kubernetes.io/service: rpodder-metrics
  endpoints:
    - port: metrics
      path: /metrics
      interval: 30s
```

This provides:

| Metric | Type | Description |
|--------|------|-------------|
| `rpodder_users_total` | Gauge | Registered users |
| `rpodder_podcasts_total` | Gauge | Indexed podcasts |
| `rpodder_episodes_total` | Gauge | Indexed episodes |
| `rpodder_subscriptions_total` | Gauge | Active subscriptions |
| `rpodder_episode_actions_total` | Gauge | Episode actions |
| `rpodder_devices_total` | Gauge | Registered devices |
| `rpodder_build_info` | Gauge | Build metadata (version, tag, sha, database) |
| `rpodder_uptime_seconds` | Counter | Seconds since process start |
| `rpodder_available_cpus` | Gauge | Available CPUs |
| `rpodder_db_pool_size` | Gauge | DB connection pool size |
| `rpodder_db_pool_idle` | Gauge | Idle DB connections |
| `process_resident_memory_bytes` | Gauge | RSS memory |
| `process_virtual_memory_bytes` | Gauge | Virtual memory |
| `process_open_fds` | Gauge | Open file descriptors |
| `process_max_fds` | Gauge | Max file descriptor limit |

### PodMonitor (alternative)

For per-pod scraping without a dedicated Service (e.g. if you want cAdvisor-like pod metrics alongside rpodder metrics), use a `PodMonitor`:

```yaml
apiVersion: monitoring.coreos.com/v1
kind: PodMonitor
metadata:
  name: rpodder
  namespace: rpodder
  labels:
    release: kube-prometheus-stack
spec:
  selector:
    matchLabels:
      app.kubernetes.io/name: rpodder
  podMetricsEndpoints:
    - port: metrics
      path: /metrics
      interval: 30s
```

!!! tip "cAdvisor metrics"
    Pod-level resource metrics (CPU usage, memory working set, network I/O) are collected automatically by kubelet's cAdvisor — no configuration needed. rpodder's `/metrics` endpoint provides **application-level** metrics that complement cAdvisor's container metrics.

## Install

```bash
helm install rpodder bjw-s/app-template \
  --version 4.6.2 \
  --namespace rpodder --create-namespace \
  -f values.yaml
```

## Create the first user

```bash
kubectl exec -n rpodder deploy/rpodder -- rpodder user create admin yourpassword --admin
```

## Secrets management

For production, avoid putting credentials in `values.yaml`. Create a Secret and reference it with `envFrom`:

```bash
kubectl create secret generic rpodder-secrets -n rpodder \
  --from-literal=RPODDER_OAUTH_CLIENT_ID=your-client-id \
  --from-literal=RPODDER_OAUTH_CLIENT_SECRET=your-client-secret \
  --from-literal=RPODDER_PODCASTINDEX_KEY=your-key \
  --from-literal=RPODDER_PODCASTINDEX_SECRET=your-secret
```

Then uncomment the `envFrom` section in the values file.

!!! tip "Database password"
    The PostgreSQL password in this example is hardcoded for simplicity. In production, use a Secret for `POSTGRES_PASSWORD` and reference the same value in `RPODDER_DATABASE_URL`.

## ArgoCD

To manage this deployment with ArgoCD, create an Application:

```yaml
apiVersion: argoproj.io/v1alpha1
kind: Application
metadata:
  name: rpodder
  namespace: argocd
spec:
  project: default
  destination:
    namespace: rpodder
    server: https://kubernetes.default.svc
  source:
    chart: app-template
    repoURL: https://bjw-s-labs.github.io/helm-charts
    targetRevision: 4.6.2
    helm:
      valuesObject:
        # ... paste the values from above ...
  syncPolicy:
    automated:
      prune: true
      selfHeal: true
    syncOptions:
      - CreateNamespace=true
```

## Upgrading

The release workflow publishes new images to `ghcr.io/thekoma/rpodder:latest` on every push to `main`. With `pullPolicy: Always`, a rollout restart picks up the latest image:

```bash
kubectl rollout restart deployment/rpodder -n rpodder
```

Database migrations run automatically on startup.

## SQLite mode

For a simpler setup without PostgreSQL, remove the `postgres` controller and service, and change the database URL:

```yaml
controllers:
  main:
    containers:
      main:
        env:
          RPODDER_DATABASE_URL: sqlite:///app/data/rpodder.db
          RPODDER_PROVIDERS_DIR: /app/data/providers

persistence:
  data:
    type: persistentVolumeClaim
    accessMode: ReadWriteOnce
    size: 1Gi
    globalMounts:
      - path: /app/data
```

!!! note "readOnlyRootFilesystem"
    When using SQLite with `readOnlyRootFilesystem: true`, make sure the database path points to the mounted volume, not the read-only root filesystem.
