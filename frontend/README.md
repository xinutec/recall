# recall web

Angular 22 (zoneless, signals, standalone) with Angular Material, served by
recalld (`--frontend`) on the same origin as `/api`. Run from `nix develop`.

```sh
pnpm start              # dev server; proxy.conf.json sends /api to localhost:8000
pnpm run lint
pnpm exec ng test --watch=false
pnpm run e2e            # Playwright, e2e/
../scripts/recall-build-frontend.sh    # the image's build, into dist/recall-web/browser
```

## Layout

- `src/app/features/`: one component per route (`app.routes.ts`): timeline,
  search, check, labels, sessions, session, tags
- `src/app/shared/`: the line sheet, player, confirm dialog
- `src/app/generated/`: API types from recalld's structs (`scripts/gen-types.sh`)
- `recall-api.ts`: the client for mutations; `models.ts`, `format.ts`: types and
  display helpers

## Offline

The service worker (`ngsw-config.json`) keeps the app, and what was read: the
session list, tags, speakers and every conversation page opened, network first
with no timeout, so online is always fresh, never a copy passed off as fresh,
and offline is the last copy, for 30 days. Online, the
Sessions, Tags, meeting and Timeline screens show that copy at once while the
fresh one loads (`shared/kept.ts`, read straight from the worker's cache); a
meeting's lines and voice names stay read only until the fresh one is in, since
they may have been rendered again since. Played audio is kept two days, served
from the copy first. Nothing is fetched ahead,
and nothing is written offline: a change there fails as it does with recall
down. Signing out (`POST /logout`) clears it all (`Clear-Site-Data`).
`e2e/offline-read.spec.ts` runs with a real worker, in its own Playwright
project, since `page.route` cannot see past one.
