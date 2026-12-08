---
version: 1
slug: "src-pipeline-tsx"
primary_target: "src/Pipeline.tsx"
related_targets: ["src/ProjectHub.tsx"]
---

## Direction contract
THESIS: The repository pipeline is the source of truth for a commit's tests, image preparation and publication. A failed test visibly stops later stages.
OWN-WORLD: Preserve the monochrome shadcn operations shell and shared project sidebar. Pipeline has its own sidebar route; execution lives in deployment details.
STORY: Copy the versioned YAML example, commit it, and inspect real sequential stage status, timing and bounded logs. Missing YAML retains the configured Docker workflow; invalid YAML fails clearly.
FIRST VIEWPORT: Project Pipeline page shows only a short supported-formats description and latest detected execution. An information icon opens an accessible modal containing the copyable YAML example, execution notes and container configuration link. Deployment details show named stage buttons above a single selected-stage console, with follow-execution control.
FORM: Established Operate extension. seed: none (unavailable).
FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance

## Finish evidence
Reviewer disposition: ship for the partial-log and legacy image-mode corrections, with regression tests. Frontend tests cover opening, Escape dismissal, focus return, hidden help content and exact commit links. Personal workspace and infrastructure labels were removed. Native Safari was unavailable during the final modal visual check; no final mobile visual approval is claimed. Real Go retry completed all three stages and its published HTTP endpoint returned version 3 successfully.
