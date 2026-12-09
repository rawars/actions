---
version: 1
slug: "src-admin-access-tsx"
primary_target: "src/AdminAccess.tsx"
related_targets: ["src/GitHubSetup.tsx", "src/main.tsx"]
---

## Direction contract
Mode: Operate. Extend the established monochrome Geist/shadcn interface. Single-column forms name the next step: unlock with server password, create admin, then configure GitHub. Login and logout stay independent from repository authorization. Keep commands legible, passwords masked, and errors inline with recovery actions. No new raster assets or visual-world replacement.

## Verification
Native Safari checked unlock, admin creation and transition to GitHub settings, logout, invalid login and successful login. Desktop 1294×870 and responsive 390×844 login/error layouts fit without clipping. The Docker image serves the built frontend, not Vite. The first build exposed a missing canonical YAML example in the build context; Dockerfile now copies examples. The finish reviewer requested fixing the hidden setup-key registration button; regression now confirms an authenticated local admin can submit without another key. Reviewer disposition: ship at code and packaging scope; native visuals verified by root. Session label is real admin identity, not the previously removed fictitious workspace label.
