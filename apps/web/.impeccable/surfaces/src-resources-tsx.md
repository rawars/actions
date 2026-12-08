---
version: 1
slug: "src-resources-tsx"
primary_target: "src/Resources.tsx"
related_targets: ["src/ProjectHub.tsx"]
---

## Direction contract
THESIS: Manage the image, persistent storage and networks belonging to the current project, without presenting a host-wide Docker administrator.
OWN-WORLD: Preserve the monochrome shadcn product shell, Geist text, compact controls and fine borders. Independent project sidebar routes lead to Imágenes, Volúmenes, Redes and Contenedor. No nested resource tabs.
STORY: Inspect deployed image IDs, create a project volume or network, then explicitly configure mounts and network membership for the next deployment. Current attached networks remain visible, including Docker's default bridge.
FIRST VIEWPORT: Shared project header and persistent sidebar; scoped resource description and refresh; image inventory or resource name/create form with inventory; Contenedor has source configuration followed by mounts and networks. Empty, loading and error states use real responses.
FORM: Established Operate extension. seed: none (unavailable).
FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance

## Finish review and verification
The finish reviewer confirmed the project-scoped, independent navigation in desktop and 390×844 captures. Two material backend findings were fixed: persist installation identity across restored paths, and require confirmed candidate removal before predecessor restart. The reviewer scored both fixes resolved with disposition ship limited to those fixes. No further defect sweep was performed. Tests passed: 29 API tests, one explicitly run Docker integration test (persistent volume across replacement plus two networks), and 27 frontend/client tests. Frontend build, Rust build/clippy, formatting and whitespace checks passed; lint retains the existing Fast Refresh warnings. Detector returned no findings. No new raster assets. The running server was updated and the published Go application and isolated analytics script both returned 200; Safari was restored to desktop and left on the real project image inventory. The legacy resources route redirects to images. Existing monochrome tokens and product shell are preserved.
