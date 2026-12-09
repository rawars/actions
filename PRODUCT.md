# Actions
<!-- impeccable:product-schema 1 -->

## Platform
web

## Stack
Monorepo: Vite + React + TypeScript, shadcn/ui, Vitest in apps/web; Rust + Axum API in apps/api.

## Product Purpose
Public platform to automatically deploy and manage Docker containers from Git repositories.

## Users
Developers connecting repositories and configuring automated deployments.

## Capabilities and Constraints
First surface: create a project from a repository, configure its branch, Dockerfile, port and environment variables. Each self-hosted installation registers its own GitHub App through a protected administrator wizard. Users authorize GitHub, search and select repositories accessible to both their account and the App installation. The Rust API handles credentials and sessions. Server-side project records and Docker settings are persisted with monitoring; the form also saves a local draft. Opt-in deployments build and publish the detected commit on the local Docker host.

## Brand Commitments
Black, white and gray shadcn/ui interface. Familiar single-page project import flow with expandable settings. Do not mention competitors in product copy.

## Evidence on Hand
A separate rawars/deploy-lab-go sandbox demonstrates GitHub pushes, CI and automatic deployment. Actions has now deployed this sandbox on the local Docker host.

## Change Detection
Periodic outbound GitHub queries are the only implemented detection mode. Default interval: five minutes, selected during installation (one to sixty minutes). The server persists monitored branches and detected changes. Webhooks are deferred. Detection queues Docker builds for projects that explicitly enable deployment.

## Project Operations
Project list, overview, deployment history and individual execution pages, runtime logs, and encrypted production environment settings use real persisted data. Traces show an explicit unavailable state until instrumentation ingestion exists. Deployments use a candidate HTTP check before replacing the prior managed container; published ports are currently local and dynamic.

## Analytics
HTTP gateways measure production traffic for any container language. The project Analítica surface offers separate API/HTTP and browser Web views, usable together. Browser capture requires the same-origin script in the deployed app; data remains local and bounded. Counts are retained events, sessions are daily browser-tab segments, and latency is time to upstream headers. OpenTelemetry traces remain a separate pending capability.

## Project Docker resources
Independent project sidebar routes expose Imágenes, Volúmenes, Redes and Contenedor. Users inspect images used by their deployments, create project-owned named volumes and bridge networks, and explicitly save source/mount/network configuration for the next deployment. Existing container attachments are visible. No host-wide Docker inventory, bind mounts or resource deletion is exposed. Registry source runs by immutable image ID. Shared writable volumes use a controlled restart and safe predecessor recovery; data migrations are not reverted.

Repository pipelines now support versioned actions.yaml/actions.yml tests, image construction and deployment. Execution details show real stage status, timing and logs. The Pipeline page uses a brief formats description and an information modal for examples and guidance; the sidebar omits artificial personal workspace and infrastructure labels.

Each installation first unlocks with a server-only bootstrap password and creates the local admin account. Admin authentication protects all management APIs before GitHub integration; GitHub sessions remain separate repository authorization. Docker installation packages the frontend/API together with Docker CLI, host networking on Linux and a host Docker socket. Releases are versioned images plus a Compose asset.

Persistence uses a local SQLite database with atomic legacy JSON import, transactional deployment snapshots, separate logs/events tables and online database backups. GitHub credentials and encryption keys remain private files. Deployment operations remain single-host and single-worker; SQLite does not introduce multi-instance scheduling.

Per-project retention supports preview, explicit manual cleanup, opt-in hourly batches, protected active/recovery/rollback versions, archived log expiration and conservative owned Docker image cleanup. Volumes, networks, external images and global build caches are excluded. Policies and reports persist in SQLite schema2.

GitHub identity sessions persist encrypted across API restarts for their original maximum eight-hour lifetime, with durable logout/disconnect revocation. Local admin login resolves GitHub authentication before project rendering and preserves deep links during OAuth renewal.

Execution details now use a light stage navigator and multiple expandable log sections with real status/duration, numbered output, literal highlighted search and follow-execution selection that survives polling. Legacy builds/rollbacks expose only their recorded aggregate log, with no invented per-stage history.
