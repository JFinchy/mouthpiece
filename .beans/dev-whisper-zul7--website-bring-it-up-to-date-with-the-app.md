---
# dev-whisper-zul7
title: 'Website: bring it up to date with the app'
status: completed
type: task
created_at: 2026-12-30T19:09:48Z
updated_at: 2026-12-30T19:09:48Z
---

Audit site/ against the app (0.9.1): fix what's wrong or stale, add the features that are missing.

- [x] audit every page
- [x] home page
- [x] features page
- [x] guides page
- [x] roadmap
- [x] check links, layout and claims

## Notes (2026-12-30, branch `site-refresh`)

- Screenshots in `site/media/` come from the mock UI with sample data (temporary Playwright spec, since removed).
- Roadmap: released-but-unchecked work stays "In testing"; dropped the "stable codesigning" item (done, and development-only).
- Verification: a script loaded all four pages at 1280 and 390 px: `NO PROBLEMS` (no console errors, missing links or anchors, duplicate ids, broken images or overflow). `node --check site/roadmap.js` OK; no dangling roadmap ids.
