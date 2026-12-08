---
version: 1
slug: "src-analytics-tsx"
primary_target: "src/Analytics.tsx"
related_targets: ["src/ProjectHub.tsx"]
---

## Direction contract
THESIS: Analítica answers whether a deployed service is being used and responding correctly. HTTP requests and browser page views remain separate.
OWN-WORLD: Extend the established white, black and neutral shadcn interface, Geist text, compact controls and thin borders. Preserve the persistent project sidebar and client-side navigation.
STORY: Select API or Web, scope time and deployment, inspect activity and endpoints or pages, and understand capture setup when no events exist. Numbers always come from local collected events.
FIRST VIEWPORT: Shared project header; API/Web tabs with time, deployment and path filters; joined summary band above a full-width activity chart; detailed ranked tables below. Web setup is an inline disclosure with the exact script snippet. No illustrative data.
FORM: Established Operate dashboard extension; no replacement visual world. seed: none (unavailable).
FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance

## Verification
Safari desktop and 390×844 responsive mode inspected with five actual sandbox HTTP requests. The requested installation-summary block is absent from the project list. API and Web controls preserve client-side navigation. Tests: 24 Rust API tests and 21 frontend/client tests passed; frontend build and Rust clippy passed. The detector returned no findings. No raster assets ship in this extension.

## Review fixes
Web integration instructions now precede the empty chart and empty ranked tables are omitted. Chart axis text is rendered in HTML at a fixed readable font size, outside the scaled SVG.

## Finish outcome
The reviewer scored Web onboarding resolved and mobile axes partially verified (numeric labels checked, temporal axis not yet checked). The build thread completed the temporal-axis check in Safari at 390×844: both dates and times are readable in full alongside the numeric scale. No further UI edits followed. Safari was restored to desktop and left on the project list with the installation panel absent. The review scope is these two fixes, not a whole-product approval. Incumbent monochrome tokens and shared navigation are preserved; no visual-world replacement was made.
