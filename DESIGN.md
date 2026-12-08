# Interface system

Actions uses a restrained monochrome product interface: warm-free white canvas, near-black text and primary actions, neutral borders and muted supporting text. Dark appearance mirrors these roles. Use shadcn/ui primitives, a sans serif face, 6–10px control corners, a 4px spacing scale, and thin separators. Repository names, file paths and environment keys use monospace.

The new-project surface is an Operate screen. A compact workspace header leads to a centered single-page import form and a quiet repository summary. Advanced Docker settings and environment variables expand inline. Validation is field-specific, submission announces a local-only save honestly, and drafts never persist secret values.

The GitHub integration extends this system with an administrator setup page (installation details → registration → account connection) and a repository selector with account filters, search, paging, and explicit disconnected, loading, empty and error states. Keep integration credentials and diagnostic configuration in the setup surface.

Project operations use a persistent left navigation, workspace breadcrumb, compact toolbar and a shared monochrome system. Overview summarizes the real production container; deployment lists link to deep execution routes with status, timing, stages and two log tabs. Logs support search and live/pause. Environment values stay masked. Traces have an honest unavailable state. No invented metrics or screenshots are used.

Analytics extends the persistent project navigation with API/HTTP and Web views. Shared period, deployment and pathname filters precede a joined summary band, full-width activity chart and compact ranked tables. Empty and partial-data states describe the actual collector. Web integration stays in an inline disclosure. The project list devotes its work area to application cards; it has no installation-summary panel.

Images, volumes and networks have independent project-sidebar entries, alongside container configuration. Compact scoped tables and inline create forms inherit the operations shell; do not nest them under a resource tab bar or frame them as management of the Docker host. Show current container attachments separately from project-created resource inventory.

Repository pipelines now support versioned actions.yaml/actions.yml tests, image construction and deployment. Execution details show real stage status, timing and logs. The Pipeline page uses a brief formats description and an information modal for examples and guidance; the sidebar omits artificial personal workspace and infrastructure labels.
