# Actions

Self-hosted Docker deployments from GitHub, with a monochrome React interface and a Rust API. Each installation owns its GitHub App. Marketplace publication and incoming webhooks are not required.

## Install on a Linux server

The production image contains the Rust API, built frontend and Docker CLI. There is no Vite server in production. Docker Engine and the Compose plugin must be installed on the server.

From this source checkout:

```sh
docker compose up -d --build
docker compose exec actions actions-api admin initial-password
```

Open `http://localhost:8080` on the server, or use `ssh -L 8080:127.0.0.1:8080 user@server` from your computer and open that same URL. Unlock Actions, create the password for `admin` (at least 12 characters), then configure GitHub. Once created, the initial password is invalid and its file is removed. The password hash is stored with Argon2id; local admin sessions expire after eight hours, on logout or on API restart. Authentication attempts are limited installation-wide. Keep the admin password in your password manager.

For access through a domain, set `ACTIONS_PUBLIC_URL=https://actions.example.internal` before starting Compose and put an HTTPS reverse proxy on the host in front of `127.0.0.1:8080`. Private DNS/certificates are supported; callbacks must be reachable by the browser. Plain HTTP is restricted to localhost.

The supplied Compose files use **host networking on Linux** so existing loopback deployment ports and health checks remain reachable. Access to the Docker Engine comes from `/var/run/docker.sock`, independently of network mode. The socket grants host-level Docker administration; only trusted administrators should access this installation. No privileged container or TCP Docker daemon is required. Docker Desktop host networking requires its optional host-networking feature; the server installation target is Linux Docker Engine.

Data is persisted at `/var/lib/actions` by default. `ACTIONS_DATA_DIR` may override it, but it must be an absolute path mounted at the **same path on the host and inside Actions**, because sibling test containers bind-mount source workspaces through the host daemon. Do not run multiple Actions processes against one data directory. Back up this directory and Docker volumes together; it contains encrypted runtime secrets and their encryption key. Published applications currently use loopback gateway ports: reach them through an SSH tunnel or a host reverse proxy. Stable public application routing remains separate work.

Recover a forgotten admin password from the server (the new password travels over stdin, not a command argument):

```sh
read -r -s -p 'New admin password: ' ACTIONS_NEW_PASSWORD; echo
printf '%s' "$ACTIONS_NEW_PASSWORD" | docker compose exec -T actions actions-api admin reset-password
unset ACTIONS_NEW_PASSWORD
docker compose restart actions
```

### Versioned installations and releases

The release workflow runs checks, builds `linux/amd64` and `linux/arm64` images, publishes `ghcr.io/rawars/actions:<version>` and attaches `compose.release.yaml` to a GitHub Release when a `vX.Y.Z` tag is pushed. This prepares release publishing; it does not mean an image has already been published. The GHCR package must be public for anonymous installations. Prefer an explicit version or immutable image digest rather than a moving `latest` tag.

After a release has been published, download its Compose file and run (replace `X.Y.Z` with that release):

```sh
ACTIONS_VERSION=X.Y.Z docker compose -f compose.release.yaml up -d
ACTIONS_VERSION=X.Y.Z docker compose -f compose.release.yaml exec actions actions-api admin initial-password
```

Keep `ACTIONS_VERSION` and `ACTIONS_PUBLIC_URL` in a local `.env` file for subsequent commands. To update, back up data, select the new version, then run `docker compose -f compose.release.yaml pull` and `docker compose -f compose.release.yaml up -d`. Replacing the Actions container preserves the installation and admin password. Downgrades are only safe when the target release supports the existing data format.

## Run locally

Requires Node.js, stable Rust, Docker CLI and a running Docker daemon. From the repository root:

```sh
npm install
npm run dev:api
```

In another terminal:

```sh
npm run dev
```

Open `http://localhost:5175`, obtain the initial password with `./target/debug/actions-api admin initial-password`, unlock the installation and set the `admin` password. Vite proxies `/api` to `127.0.0.1:3001`. Environment settings in `.env.example` are examples; the API reads process environment variables, not dotenv files.

## SQLite storage and migration

`actions.sqlite3` holds projects, changes, deployments, per-deployment log lines, encrypted environment values, analytics events, and the local admin password hash. Tables have separate rows and indexes; complex execution snapshots retain JSON fields for compatibility. The API currently keeps working state in memory and commits it through SQLite transactions. No database service/container is required. SQLite is bundled in the binary.

Schema version 2 uses WAL, foreign keys, a five-second busy timeout and full synchronous durability. At first startup, legacy `monitoring.json`, `analytics.json` and `admin.json` are validated and imported in one transaction. Original files remain untouched and a private `legacy-json-backup-*` directory is created. Subsequent starts use SQLite exclusively; changing a legacy JSON file has no effect. Invalid input stops startup without marking migration complete. Unknown newer schema versions are rejected.

Stop the old API before upgrading so no legacy writer runs during import. Do not run two API instances against the same data directory. Do not downgrade to a JSON-based Actions build against this directory: it would read stale files. To reverse the migration, stop Actions and restore the complete pre-upgrade backup with the matching older binary.

GitHub App credentials (`github.json`), encryption key (`environment-key`), bootstrap/setup keys and installation identity remain protected files outside the database. Docker images, containers, networks and volume contents remain in Docker. The SQLite file and backup files are created with mode 0600 on Unix; preserve the entire private data directory with backups.

Create a consistent SQLite backup while the API is running:

```sh
# Source checkout:
./target/debug/actions-api database backup /absolute/path/actions-backup.sqlite3
# Docker, saving into the mounted persistent directory:
docker compose exec actions actions-api database backup /var/lib/actions/actions-backup.sqlite3
```

The destination must not already exist. This uses SQLite's backup API, including committed WAL pages; copying only the live `.sqlite3` file is not a safe backup. Also back up the separate key/credential files and project volumes. Analytics can have up to five seconds of unflushed in-memory events, as before. For a complete filesystem backup, stop Actions first and copy the entire data directory plus Docker volume data.

## GitHub setup

1. Open `/settings/github`, choose a unique App name, optional owning organization, and polling interval (five minutes by default, one to sixty minutes).
2. Sign in as the local administrator. The GitHub wizard uses that session; no second installation key is required.
3. Continue to GitHub and confirm App creation. Actions requests read-only contents and metadata permissions. GitHub returns the registration credentials directly to the API.
4. Connect each user's GitHub account and install the App only on repositories they choose. Repository visibility is restricted by both App installation permissions and the user's permissions. Organizations may require administrator approval or an active SSO session.
5. Create a project from `/new`. Select its repository and branch. Expand **Construcción y contenedor** to opt into Docker and configure the root directory, Dockerfile path, and container port.

Only outbound access to GitHub is needed for polling. The browser must be able to reach the configured Actions origin for callbacks. An air-gapped server cannot query GitHub.com. Image pulls and Dockerfile build steps also require access to their external dependencies unless cached or mirrored.

## Deployment behavior

The first observed commit is a baseline and does not deploy. On subsequent head changes, polling records the change and queues a Docker deployment if enabled. The snapshot and queue entry are persisted together. Unchanged heads and process restarts do not create duplicate deployments. Intermediate pushes between polls can be coalesced to the latest head.

A single worker processes the persistent queue:

1. Download the exact commit with a read-only installation token scoped to its repository. Only GitHub's signed codeload redirect is followed; credentials never enter the Docker context.
2. Extract the archive with path, file type and size checks (64 MB compressed, 256 MB expanded, 20000 entries). Symlinks and special files are rejected.
3. Build with `docker build --progress=plain`, or pull the configured registry image. Both modes resolve an immutable image ID before `docker run`. Repository YAML tests run first when configured; otherwise tests execute only if the Dockerfile includes them. The Go sandbox Dockerfile also tests before compiling.
4. Start a candidate container with memory/CPU/PID limits, dropped capabilities, a read-only root filesystem, temporary `/tmp`, and bounded Docker logs. Explicitly configured project-owned named volumes and bridge networks are attached. Host bind mounts, Docker socket mounts and GitHub credentials are not accepted.
5. Publish the configured container port on a randomly assigned **127.0.0.1 host port**, and check for HTTP 2xx at `/`.
6. Start a per-deployment loopback HTTP gateway, expose that gateway as the published URL, and capture HTTP status and time to upstream response headers. Then mark it Ready and remove the preceding managed container for that project. Failed builds/startups keep the previous Ready deployment. Interrupted jobs are marked and their candidate is cleaned up after API restart.

Docker must be accessible to the API service account. Build and runtime commands use structured arguments without a shell. Use this first implementation with trusted repositories on a dedicated Docker host; access to the host's Docker daemon is privileged, and Docker builds are not a sandbox for hostile multitenant workloads. Builds have a fifteen-minute deadline. The health check currently expects HTTP success at `/`.

## Interface

- `/`: searchable project cards/list.
- `/new`: repository selection and project configuration.
- `/projects/{id}`: production summary and source/configuration details.
- `/projects/{id}/deployments`: deployment history and status filters.
- `/projects/{id}/deployments/{deploymentId}`: individual queued/running/Ready/failed deployment, stages, timestamps, build logs and runtime logs.
- `/projects/{id}/images`: image inventory derived from this project’s deployment history, including image IDs, tags, size and commit.
- `/projects/{id}/volumes`: project-owned persistent named volumes and active named mounts.
- `/projects/{id}/networks`: project-owned bridge networks and the published container’s attached networks.
- `/projects/{id}/settings/container`: Dockerfile/registry source, port, named mounts and network memberships for subsequent deployments.
- `/projects/{id}/logs`: searchable container logs with pause/live updates.
- `/projects/{id}/analytics`: HTTP traffic, endpoints, statuses, p50/p95 and recent requests; browser page views, daily tab sessions, referrers, viewport groups and page-load p75.
- `/projects/{id}/traces`: explicit unavailable state; OpenTelemetry ingestion is not implemented.
- `/projects/{id}/settings/environment-variables`: production environment keys, encrypted values, replacement and removal.
- `/deployments`: installation-wide deployment inspector.

Project configuration, detected changes, deployments, logs and encrypted environment values are stored in `actions.sqlite3` inside the data directory. The creation form also saves a local draft. Watched repositories currently act as project records; standalone projects without monitoring are not implemented.

Environment values are AES-256-GCM encrypted with a randomly generated installation key in `environment-key`. The API returns keys and update timestamps, never values. At job creation, the encrypted environment is snapshotted. Values are passed through a private temporary env file outside the build context, removed after execution. Docker administrators can inspect container environment, and application-generated logs can contain anything the application prints. `PORT` is reserved for the container port setting. Values must be single-line, at most 8192 bytes, with at most 100 keys per project. Values configured in project settings apply on the next deployment, not to already running containers. The rows in the initial creation form remain a local draft only.

Polling uses installation tokens rather than browser sessions and therefore continues after logout. The scheduler checks due branches every fifteen seconds; each interval is a minimum delay between checks. Failed requests preserve the previous commit and retry at the next interval. The last 1000 change records are retained. Build logs retain the last 2000 lines per job; container logs use Docker rotation. Images and deployment history do not yet have automatic garbage collection.

## Project images, volumes and networks

These are independent entries in the project sidebar, not a host-wide Docker dashboard. Read and mutation APIs recheck repository/user access; mutations require same-origin requests. Image inventory is derived from up to 100 deployment records, not `docker image ls` across the daemon. Resource inventory uses exact installation/project labels, with only the active project container inspected for existing attachments. Docker driver options, host paths and external networks cannot be supplied.

Create named volumes in **Volúmenes** and bridge networks in **Redes**, then choose mounts/networks in **Contenedor**. Saving updates the watched project’s next deployment configuration and does not alter the running container. Registry-image mode still uses the configured repository commit trigger; changing a registry tag alone is not a trigger. Registry access uses Docker’s existing server configuration; Actions does not accept registry credentials in image references. Up to 8 mounts, 4 networks per container and 50 project-created resources of each type are supported. Multiple network flags were exercised against Docker 29.8.1. Protected system mount targets and overlapping mount paths are rejected. Image users must have appropriate filesystem permissions on their chosen data paths.

Resource names are deterministic under a persisted `installation-id` plus the project identity, so the same volume is reused across deployments and a restored data directory can retain its namespace after moving paths. The initial ID preserves names created by the first implementation. Back up `installation-id` with the rest of the data directory, and back up Docker volume data separately; copying Actions metadata does not copy volume contents. Treat a duplicated data directory as the same installation rather than an independent installation against the same Docker daemon.

When old and new versions share a writable volume, Actions stops the predecessor before starting the candidate, with a brief interruption. After failure, it confirms candidate removal before trying to restart the predecessor. A failed/unconfirmed removal enters **Recuperación pendiente**, keeps predecessors stopped and blocks further deployments for that project. Correct Docker’s state and restart Actions so startup recovery can retry safe cleanup. Interrupted deployments persist which predecessors were paused. Application data mutations/migrations are not rolled back. Volume/network deletion, host-wide cleanup and backups are deliberately not implemented in these views; deployment cleanup preserves data resources.

Repository pipelines use one root `actions.yaml` or `actions.yml`, with `version: 1`. See [the example](examples/actions.yaml). Each commit runs tests → build/pull → deploy and health check; a failed test skips later stages. Without a YAML file the existing configured workflow remains in use. YAML overrides execution options without changing saved project settings.

Tests run sequentially in independent source copies inside Docker, with no project runtime secrets or host Docker socket. Up to 8 tests, 1–900 seconds each and 1800 seconds total; YAML is limited to 32 KB. Test images must provide `/bin/sh`. The temporary filesystem permits execution for compilers; runtime container restrictions remain separate. Use trusted repositories on this single-host installation.

Build from a Dockerfile with optional target, or use `build.image`. Referenced volumes and networks must already belong to the project. Registry-image projects probe only the two YAML paths at the exact commit before downloading source when required. Publication requires a successful HTTP health check. Failed/interrupted executions can retry the same commit; active or unresolved recovery work prevents duplicate execution.

Deployment details show stage status, duration and bounded logs (last 200 lines per stage). The Pipeline page keeps only supported formats and detected execution metadata visible; its information button opens the copyable example and execution notes in a dismissible modal.

## Local analytics

Open **Analítica** in a project. API/HTTP and Web are separate views and can both be used by the same project, including a frontend and backend served by one container. Filters scope the time (1 hour, 24 hours or 7 days), deployment and pathname. Only production deployments exist today. There is no preview-environment selector.

HTTP collection is automatic for requests passing through the **published Actions URL**. It works with any HTTP container without language-specific instrumentation. Ready deployments are migrated to a local gateway on API startup, and new deployments receive one after passing their HTTP check. The underlying Docker port remains loopback-only. On restart, the gateway attempts to reuse its previous port; if occupied it gets a new port. Application paths, query strings, methods, bodies and end-to-end headers are forwarded; analytics stores only method, sanitized pathname, response status, elapsed time and deployment identity. Hop-by-hop headers and Actions session cookies are removed. Proxy redirects are passed to the client rather than followed. Requests and responses are streamed; latency measures time to upstream headers, not body completion. Connection failures/timeouts count as 502/504. The upstream response deadline is five minutes. WebSocket upgrades are currently rejected with 501; this gateway is for HTTP applications. Direct calls to the Docker port and container-to-container calls bypass capture.

For browser analytics, include this in the deployed HTML (`index.html` for Vite, a shared layout for Astro, or a backend template):

```html
<script defer src="/_actions/analytics.js"></script>
```

The two `/_actions/` paths are reserved by the gateway. Use the Actions published URL, and permit same-origin scripts and connections in the application's CSP. There is no external collector and no CORS setup: the script and event endpoint share the application origin. Full-page loads and History API SPA transitions record page views. Load-time p75 uses Navigation Timing's loadEventEnd from completed full-page navigations; it is not Core Web Vitals or a SPA transition time. Referrers retain only a hostname. Screen groups are viewport widths, not hardware detection. Sessions use a random sessionStorage identifier hashed server-side by project and UTC day; they represent tabs and daily segments, not unique people. No cookies are set. Browser instrumentation is optional: without the script only gateway HTTP analytics is captured. Script failures are isolated from application history/navigation calls; browser API errors and failed capture requests disable/drop telemetry without throwing into the application. DNT and Global Privacy Control disable the browser script. No body, header, cookie, IP, user-agent, title, query string or URL fragment is retained in analytics. Pathnames can still contain application-defined identifiers, so do not put secrets in paths.

Browser beacons are anonymous and therefore are usage telemetry, not a trusted audit trail. The collector validates origin against the application host, content type, payload shape, identifier lengths and timing bounds, rejects bodies above 4 KB, deduplicates event IDs, and caps browser ingestion at 300 events per deployment per minute. HTTP analytics captures up to 5000 requests per deployment per minute without rate-limiting the application traffic. Local storage retains at most 50000 events across the installation and up to 7 days. If capacity or rate limits discard events, the UI warns that results can be partial; totals describe retained events. Ranked tables show the top 20 categories/top 30 endpoints and the latest 50 requests. Stored analytics is flushed transactionally to `actions.sqlite3` every five seconds and on graceful shutdown; abrupt termination can lose unflushed events. A real-time dashboard uses five-second refreshes. Dashboard reads recheck the user's GitHub repository access.

## Production API/static server

```sh
npm ci
npm run build
cargo build --release -p actions-api
ACTIONS_PUBLIC_URL=https://actions.example.com ACTIONS_DATA_DIR=/var/lib/actions ./target/release/actions-api
```

Run from the repository root or set `ACTIONS_WEB_DIR` to the absolute web build path. Use a TLS reverse proxy for frontend and `/api` on the same origin. Callback origins come exclusively from `ACTIONS_PUBLIC_URL`; HTTP is allowed only on localhost. A public domain is not required, but internal installations still need an HTTPS origin usable by their browsers outside localhost.

Persist the entire data directory with service-account-only access. On Unix it is created with mode 0700 and credential files with mode 0600. GitHub App credentials in `github.json` are protected by filesystem permissions and are not encrypted by the application. Protect the volume and backups with infrastructure encryption. Keep `environment-key` with encrypted environment backups, never in the repository.

Authorization uses PKCE and browser-bound, expiring, single-use state. Session cookies are HttpOnly, SameSite=Lax, and Secure over HTTPS. User tokens remain in server memory. API mutations check the configured origin; views recheck user repository access. Disconnect clears the local session; revocation/uninstallation is managed separately in GitHub. Sessions expire after at most eight hours and after API restart, requiring reconnection. The current server supports one API process per data directory.

## Verification

```sh
npm run build
npm test
npm run lint
cargo fmt --check
cargo test -p actions-api
cargo clippy --all-targets -- -D warnings
```

Tests use a local GitHub mock for registration, PKCE, session isolation, repository permissions, pagination, polling, persistence and queued changes. Environment tests check ciphertext authentication and API masking/ownership. Frontend tests cover form validation, repository selection, project navigation/search, successful/failed deployment views and secret editing. Analytics tests exercise an actual loopback upstream through the gateway, HTTP forwarding/status capture, beacon origin/size validation, ownership, deduplication, percentiles, retention, rate/capacity bounds and private persistence. The browser client is tested for page loads, SPA navigation, query exclusion, blocked storage and privacy signals; frontend tests cover Web/HTTP separation, filters, pause, errors and integration states. The PEM files in `apps/api/tests/fixtures` are throwaway test keys, never installation credentials.

## Current limits

Single-host Docker and GitHub.com only. Container URLs use dynamic loopback ports; stable domains, routing, remote Docker/Kubernetes, volume backup/restore controls, build secrets, build variables, automatic retries and OpenTelemetry span ingestion remain future work. Stopping/removing a watch stops future monitoring; it does not stop a previously published container. The normal UI does not delete deployed resources automatically except when replacing an older managed container.

If registration fails after GitHub creates the App, inspect the registration before creating another App. Importing an existing App or changing the installation-wide polling interval after registration is not implemented.

Rollback: open a previously published (superseded) deployment and choose “Restaurar esta versión”, then confirm. A new execution reuses its exact local image SHA256 and saved runtime configuration/secrets; it skips repository tests and image construction, checks project resources and HTTP health, and publishes through the normal recovery safeguards. Missing images fail safely without pulling a mutable tag. Volume contents and database migrations are not reverted. Rollback does not change the watched branch or polling head; future commits still deploy normally.

## Retention and cleanup

Each project's Retención page saves its own policy and previews candidate history. Defaults are automatic cleanup off, 20 deployment records, 30-day deployment age, 5 previous successful versions for rollback, and 7-day archived logs. An expired/over-count terminal record is a candidate; the active deployment, in-progress/recovery work, predecessor references and protected rollback versions always take precedence over limits. Protected versions retain their logs. Current runtime logs already rotate at three 10 MB files; analytics keeps its existing 7-day/50000-event limits.

Manual cleanup requires confirmation. Automatic cleanup runs at most hourly per enabled project, deferring while deployment or maintenance work holds the shared gate. Each batch attempts up to 10 old deployments; a persisted cursor prevents unverifiable resources from starving later candidates. Reports list completed removals and conserved resources. Expired logs can be cleared from retained terminal records and show an explicit expiration notice. The report and history changes commit together in SQLite. Deleting rows makes database pages reusable; it does not promise to shrink the database file immediately.

Cleanup never invokes global Docker prune, force-removes containers/images, removes networks/volumes, or clears shared build caches. It removes only stopped containers with matching installation/project labels, using immutable inspected IDs. Owned build images need matching installation/project/origin labels, one exact Actions build tag and no retained configuration/deployment or Docker container reference. Images from external registries are conserved. Older build images without exclusive ownership evidence remain with a report instead of being guessed at; their metadata remains available for a later attempt. A tagged image created before its image ID was persisted is resolved using the exact per-deployment tag and the same ownership checks. Docker removal preceding a database failure is safe to retry.

SQLite migration 1→2 adds retention policies without altering existing deployment records. New builds/containers carry installation ownership labels. Upgrading a container does not enable automatic cleanup or delete existing history.

GitHub browser sessions now survive API/container restarts for their original lifetime (at most eight hours). Opaque session IDs remain in HttpOnly cookies; only hashed IDs name private files in `github-sessions/`. Access tokens are AES-GCM encrypted with the existing `environment-key`, with the cookie identity, GitHub identity and original expiry bound as authenticated context. The same data directory must be preserved. Logging out, disconnecting GitHub, or receiving a GitHub authorization failure revokes the persisted session as well as its memory cache. Restoration never extends its lifetime.

After a local admin login, Actions verifies GitHub before mounting the requested project. If GitHub authentication has expired or predates encrypted session persistence, it starts the existing OAuth connection flow automatically and preserves the requested path, query and fragment. A project authentication/network failure no longer appears as a missing project. No repository access check is bypassed by restoring a session.

Execution output uses a light, responsive stage navigator with independently expandable sections, status and duration. Literal search highlights matching retained lines without renumbering them. Explicit stage selection and expanded sections survive polling; following execution returns to the current stage. Legacy deployments and rollbacks display their aggregate recorded output rather than invented historical stage logs.
