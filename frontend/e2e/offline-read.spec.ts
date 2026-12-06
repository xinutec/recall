import { expect, test, type Page } from '@playwright/test';
import { expectIconFontLoaded } from '@xinutec/ui-harness';

// What was read online can be read again with no network: the meeting list and
// a meeting's transcript come from the service worker's data cache. Nothing is
// fetched ahead; only what was opened. (harness.mjs answers the API.)
//
// Each test starts as a returning user: the first visit only installs the
// worker, which serves nothing until the page is loaded again.

/** Load `path` once to install the worker, then again under its control. */
async function installed(page: Page, path: string): Promise<void> {
  await page.goto(path);
  await page.waitForFunction(() => navigator.serviceWorker?.controller != null, null, {
    timeout: 35_000,
  });
  await page.reload();
}

/** Until the worker controls the page and `path` is in one of its data caches. */
async function cached(page: Page, path: string): Promise<void> {
  await page.waitForFunction(() => navigator.serviceWorker?.controller != null, null, {
    timeout: 35_000,
  });
  await page.waitForFunction(
    async (want) => {
      for (const key of await caches.keys()) {
        if (!key.includes(':data')) continue;
        const keys = await (await caches.open(key)).keys();
        if (keys.some((r) => new URL(r.url).pathname === want)) return true;
      }
      return false;
    },
    path,
    { timeout: 20_000 },
  );
}

/** Until the whole app shell is cached: going offline mid-prefetch flakes. */
async function shellCached(page: Page): Promise<void> {
  await page.waitForFunction(
    async () => {
      const manifest = (await (await fetch('/ngsw.json')).json()) as {
        assetGroups?: { name: string; urls: string[] }[];
      };
      const want = manifest.assetGroups?.find((g) => g.name === 'app')?.urls.length ?? Infinity;
      for (const key of await caches.keys()) {
        if (key.includes('assets:app:cache')) {
          return (await (await caches.open(key)).keys()).length >= want;
        }
      }
      return false;
    },
    null,
    { timeout: 35_000 },
  );
}

test('a meeting read online can be read again offline', async ({ page, context }) => {
  await installed(page, '/sessions');
  await page.getByText('Budget meeting').click();
  await expect(page.getByText('The budget for next quarter stays where it is.')).toBeVisible();
  await shellCached(page);
  await cached(page, '/api/conversations');
  await cached(page, '/api/sessions');

  await context.setOffline(true);
  await page.reload();
  await expect(page.getByText('The budget for next quarter stays where it is.')).toBeVisible();

  await page.goto('/sessions');
  await expect(page.getByText('Budget meeting')).toBeVisible();
  await expect(page.locator('.session').getByText('work')).toBeVisible();
  // The icon font too, or every icon reads as its name.
  await expectIconFontLoaded(page);
});

test('audio played online is kept a while, without fetching any ahead', async ({
  page,
  context,
}) => {
  await installed(page, '/sessions');
  const online = await page.evaluate(() => fetch('/api/audio/1').then((r) => r.status));
  expect(online).toBe(200);
  await cached(page, '/api/audio/1');
  const ahead = await page.evaluate(async () => {
    for (const key of await caches.keys()) {
      if (!key.includes(':data')) continue;
      const keys = await (await caches.open(key)).keys();
      if (keys.some((r) => r.url.includes('/api/audio/2'))) return true;
    }
    return false;
  });
  expect(ahead).toBe(false);

  await context.setOffline(true);
  const offline = await page.evaluate(() =>
    fetch('/api/audio/1')
      .then((r) => r.status)
      .catch(() => 0),
  );
  expect(offline).toBe(200);
});
