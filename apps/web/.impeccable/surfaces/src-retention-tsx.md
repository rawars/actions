---
version: 1
slug: "src-retention-tsx"
primary_target: "src/Retention.tsx"
related_targets: ["src/ProjectHub.tsx", "src/App.css"]
---

## Direction contract
Mode: Operate. Extend the existing monochrome shadcn project shell. Retención is a project sidebar option. Keep policy fields, preview, irreversible-action confirmation and persisted results distinct and plainly named. Automatic cleanup starts disabled. Active and rollback versions are explicitly protected; preserved resources and errors must remain visible. No new imagery or visual-world changes.

## Evidence
Frontend tests cover dirty-policy gating, preview, cancellation, explicit confirmation, active-job blocking, server failures and persisted report refresh. Backend tests cover scope, ownership, recovery references, SQLite migration and maintenance exclusion. Real disposable Docker integration verified in-use image preservation, immutable stopped-container deletion, external registry rollback history cleanup without removing its image, and cleanup after a build's image_id persistence gap. Reviewer disposition ship is limited to those three targeted fixes; visual check is owned by root.

Native verification completed on the real Ubuntu installation: desktop 1294×870 and mobile 390×844, including all policy fields, preview, empty result and scroll access. Automatic cleanup stayed off and no real project history was removed. No clipping or sidebar/session control overlap observed. The user then supplied evidence of a separate post-login GitHub-session loss; the auth fix preserves encrypted sessions and gates project rendering. Its reviewer disposition is ship at session persistence/login-state scope, with regression coverage.
