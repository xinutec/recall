import { expect, test, type Page, type Route } from '@playwright/test';
import { expectBackClosesOverlay, expectUpInTheBar } from '@xinutec/ui-harness';

import type {
  CaptureState,
  ConversationPage,
  Ok,
  SpeakerNames,
  Transcript,
} from '../src/app/models';
import { captureOff } from './capture-mock';

// Hermetic: every /api call is mocked here, so the e2e touches no real data.

function turn(id: number, speaker: string, cluster: string, text: string): Transcript {
  return {
    id,
    start: '2026-01-15T09:35:50Z',
    end: '2026-01-15T09:35:55Z',
    text,
    language: 'en',
    speaker: { kind: 'named', name: speaker },
    confidence: 0.9,
    model: 'diarized',
    tier: 'diarized', // diarized => session is "ready", so the palette is offered
    hidden: null,
    hiddenAs: null,
    audioUrl: `/api/audio/${id}`,
    source: 'm',
    cluster,
    wordsChecked: false,
  };
}

/** Off, settled: the state the capture long-poll answers when nothing changes. */
const CAPTURE = {
  running: false,
  until: null,
  held: false,
  desiredRunning: false,
  desiredUntil: null,
  desiredHeld: false,
  settled: true,
  micReachable: true,
  stateToken: 'x',
} satisfies CaptureState;

function makePage(turns: Transcript[]): ConversationPage {
  return {
    items: [
      {
        start: turns[0].start,
        end: turns[turns.length - 1].end,
        turnCount: turns.length,
        speakers: ['Oskar', 'Dr. Lee'],
        preview: 'x',
        moments: turns.map((t) => ({
          start: turns[0].start,
          end: turns[turns.length - 1].end,
          primary: t,
          alternates: [],
          sources: ['m'],
        })),
      },
    ],
    hasMore: false,
  };
}

async function mockApi(page: Page, turns: Transcript[]): Promise<void> {
  const conversationPage = makePage(turns);
  await page.route('**/api/**', (route: Route) => {
    const url = route.request().url();
    if (url.includes('/api/conversations')) return route.fulfill({ json: conversationPage });
    if (url.includes('/api/speakers')) {
      return route.fulfill({ json: { names: ['Oskar', 'Dr. Lee'] } satisfies SpeakerNames });
    }
    if (url.includes('/api/capture')) return route.fulfill({ json: CAPTURE });
    if (url.includes('/api/no-speech')) return route.fulfill({ json: { ok: true } satisfies Ok });
    if (url.includes('/api/capture')) return route.fulfill({ json: captureOff });
    return route.fulfill({ status: 204, body: '' });
  });
}

const SHORT = [
  turn(1, 'Oskar', 'SPEAKER_01', 'I have already made'),
  turn(
    2,
    'Dr. Lee',
    'SPEAKER_00',
    'a list of errands and we want to make sure we get through every one of them today',
  ),
];

// Long enough that the transcript scrolls well past one screen — the case where an
// in-flow toolbar would land far below the tapped line.
const LONG = Array.from({ length: 40 }, (_, i) => {
  if (i === 0) return turn(1, 'Oskar', 'SPEAKER_01', 'My very first question for you today.');
  return i % 2 === 0
    ? turn(i + 1, 'Oskar', 'SPEAKER_01', `Point number ${i + 1} that I wanted to raise today.`)
    : turn(i + 1, 'Dr. Lee', 'SPEAKER_00', `Right, and the answer to ${i + 1} is as follows.`);
});

async function tapFixWords(page: Page, text: string): Promise<void> {
  const line = page.locator('span.t', { hasText: text });
  await expect(line).toBeVisible();
  await line.click();
  const fix = page.getByRole('button', { name: /fix words/i });
  // No scrolling: the sheet comes to the thumb, wherever the line is.
  await expect(fix).toBeInViewport();
  await fix.click();
  await expect(page.getByLabel('Words')).toBeInViewport();
  await expect(page.getByRole('button', { name: 'Save' })).toBeInViewport();
}

test('Fix words opens in the sheet, on screen (Pixel 9)', async ({ page }) => {
  await mockApi(page, SHORT);
  await page.goto('/sessions/test');
  await tapFixWords(page, 'a list of errands');
});

test('Fix words is on screen for a line at the top of a long transcript', async ({ page }) => {
  await mockApi(page, LONG);
  await page.goto('/sessions/test');
  await tapFixWords(page, 'My very first question');
});

test('Nobody spoke closes the sheet and can be undone (Pixel 9)', async ({ page }) => {
  await mockApi(page, SHORT);
  const posted: unknown[] = [];
  page.on('request', (r) => {
    if (r.method() === 'POST' && r.url().includes('/api/no-speech')) {
      const body: unknown = r.postDataJSON();
      posted.push({ [r.url().endsWith('/undo') ? 'undo' : 'hide']: body });
    }
  });
  await page.goto('/sessions/test');
  await page.locator('span.t', { hasText: 'I have already made' }).click();
  const nobody = page.getByRole('button', { name: 'Nobody spoke' });
  await expect(nobody).toBeInViewport();
  await nobody.click();
  await expect(nobody).toBeHidden();
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(() => posted).toEqual([{ hide: { id: 1 } }, { undo: { id: 1 } }]);
});

test('naming a voice from a suggestion saves only that name (Pixel 9)', async ({ page }) => {
  await mockApi(page, SHORT);
  const posted: unknown[] = [];
  page.on('request', (r) => {
    if (r.method() === 'POST' && r.url().endsWith('/voice')) posted.push(r.postDataJSON());
  });
  await page.goto('/sessions/test');
  const field = page.getByRole('combobox', { name: 'Name for Voice 1' });
  await field.fill('Dr');
  await page.getByRole('option', { name: 'Dr. Lee' }).click();
  await expect.poll(() => posted).toEqual([{ cluster: 'SPEAKER_01', name: 'Dr. Lee' }]);
  // Tapping away afterwards changes nothing.
  await page.locator('h3', { hasText: "Who's speaking" }).click();
  await page.waitForTimeout(200);
  expect(posted).toHaveLength(1);
});

test('a typed name is saved on tapping away, with or without suggestions open', async ({
  page,
}) => {
  await mockApi(page, SHORT);
  const posted: unknown[] = [];
  page.on('request', (r) => {
    if (r.method() === 'POST' && r.url().endsWith('/voice')) posted.push(r.postDataJSON());
  });
  await page.goto('/sessions/test');
  const heading = page.locator('h3', { hasText: "Who's speaking" });
  await page.getByRole('combobox', { name: 'Name for Voice 1' }).fill('Sam');
  await heading.click();
  await page.getByRole('combobox', { name: 'Name for Voice 2' }).fill('Osk');
  await expect(page.getByRole('option', { name: 'Oskar' })).toBeVisible();
  await heading.click();
  await expect
    .poll(() => posted)
    .toEqual([
      { cluster: 'SPEAKER_01', name: 'Sam' },
      { cluster: 'SPEAKER_00', name: 'Osk' },
    ]);
});

test('a hidden line shows on request and "Someone spoke" takes it back (Pixel 9)', async ({
  page,
}) => {
  const hidden = {
    ...turn(3, 'Oskar', 'SPEAKER_01', 'Thank you.'),
    hidden: 'nobody spoke',
    hiddenAs: 'nobodySpoke',
  } satisfies Transcript;
  await page.route('**/api/**', (route: Route) => {
    const url = route.request().url();
    if (url.includes('/api/conversations')) {
      const asked = new URL(url).searchParams.get('hidden') === 'true';
      return route.fulfill({ json: makePage(asked ? [...SHORT, hidden] : SHORT) });
    }
    if (url.includes('/api/speakers'))
      return route.fulfill({ json: { names: [] } satisfies SpeakerNames });
    if (url.includes('/api/capture')) return route.fulfill({ json: CAPTURE });
    if (url.includes('/api/no-speech')) return route.fulfill({ json: { ok: true } satisfies Ok });
    if (url.includes('/api/capture')) return route.fulfill({ json: captureOff });
    return route.fulfill({ status: 204, body: '' });
  });
  const undone: unknown[] = [];
  page.on('request', (r) => {
    if (r.method() === 'POST' && r.url().endsWith('/api/no-speech/undo')) {
      undone.push(r.postDataJSON());
    }
  });
  await page.goto('/sessions/test');
  const line = page.locator('span.t', { hasText: 'Thank you.' });
  await expect(page.locator('span.t', { hasText: 'I have already made' })).toBeVisible();
  await expect(line).toHaveCount(0);
  await page.getByRole('switch', { name: 'Hidden lines' }).click();
  await expect(line).toHaveClass(/gone/);
  await line.click();
  await expect(page.getByText('Hidden: nobody spoke.')).toBeVisible();
  const back = page.getByRole('button', { name: 'Someone spoke' });
  await expect(back).toBeInViewport();
  await back.click();
  await expect.poll(() => undone).toEqual([{ id: 3 }]);
});

// The scaffold's wiring, which its own tests cannot see: the session declares up,
// so the bar leads with the arrow and names it; and a line's sheet is opened
// through Sheets, so back closes the sheet and leaves the session where it was.
test('a session leads with the way up, and back closes a line sheet (Pixel 9)', async ({
  page,
}) => {
  await mockApi(page, SHORT);
  await page.goto('/sessions/test');
  await expectUpInTheBar(page);
  await expectBackClosesOverlay(page, async () => {
    await page.locator('span.t', { hasText: 'I have already made' }).click();
  });
});
