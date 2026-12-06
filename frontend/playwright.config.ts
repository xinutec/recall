import { defineConfig, devices } from '@playwright/test';
import { phoneConfig } from '@xinutec/ui-harness/config';
import harness from './e2e/harness.mjs';

/**
 * The layout suite, at the Pixel's real size (412 CSS px), to catch what jsdom
 * cannot: controls clipped or hidden behind the bottom nav. The geometry, port
 * and static server come from @xinutec/ui-harness.
 *
 * It serves the built bundle, not `ng serve`, which aborts in macOS's kqueue;
 * `npm run ui-check` builds first. Every /api call is mocked.
 *
 * The harness blocks the service worker, since `page.route` cannot see
 * requests that pass through one; the offline specs run in a project
 * of their own that allows it.
 */
const base = phoneConfig(harness, devices);
const [phone] = base.projects ?? [];

/** The specs that exist to test the service worker. */
const OFFLINE = /offline.*\.spec\.ts$/;

export default defineConfig({
  ...base,
  projects: [
    { ...phone, testIgnore: OFFLINE },
    // They mock nothing in the page and test the worker itself, so they run
    // with it allowed, against the static server's own API answers.
    {
      ...phone,
      name: 'offline',
      testMatch: OFFLINE,
      use: { ...phone.use, serviceWorkers: 'allow' },
    },
  ],
});
