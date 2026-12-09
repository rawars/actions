---
version: 1
slug: "src-pipeline-execution-tsx"
primary_target: "src/PipelineExecution.tsx"
related_targets: ["src/ProjectHub.tsx", "src/App.css"]
---

## Direction contract
Mode: Operate. Preserve the project workspace, breadcrumbs and monochrome shadcn system. User supplied five execution screenshots as structural references and explicitly chose the current light theme for the entire viewer. The first viewport shows a compact stage navigation beside a searchable output panel; each stage has an expandable header, status, duration and numbered output. Multiple disclosures may stay open, explicit selection survives polling, and following execution returns to the current stage. Search is literal, highlights matches and retains original displayed line numbers. Mobile stages become a horizontally scrollable strip with the follow control still available. Legacy deployments/rollbacks expose their real aggregate log; do not invent historical per-stage output or timings. Escaped text only, no executable log markup.

## Validation
48 frontend tests passed, including literal search, empty results, line numbering, multi-stage expansion, collapse and polling selection. Native Safari verification used the real Ubuntu deployment at desktop1294×870 and a390×844 responsive viewport, including multiple open sections and8PASS matches. Keyboard disclosure activation and empty search were also tested in an isolated synthetic fixture. The reviewer requested one material follow-after-search fix: its regression failed first, then passed after explicit disclosure input was separated from programmatic search expansion. Targeted reviewer disposition: ship for both disclosure-state fixes (auto-follow after search, navigation opening a collapsed searched stage). The latter was also verified on the real Ubuntu pipeline. Final desktop and390px captures were refreshed after the correction.
