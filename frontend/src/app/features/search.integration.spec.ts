import { TestBed } from '@angular/core/testing';
import { provideZonelessChangeDetection } from '@angular/core';
import { provideRouter, withComponentInputBinding } from '@angular/router';
import { RouterTestingHarness } from '@angular/router/testing';
import { provideHttpClient } from '@angular/common/http';
import { HttpTestingController, provideHttpClientTesting } from '@angular/common/http/testing';

import { Search } from './search';
import { Transcript } from '../models';

const match = (id: number): Transcript => ({
  id,
  start: '2026-12-22T12:00:00Z',
  end: '2026-12-22T12:00:05Z',
  text: 'today again',
  language: 'en',
  speaker: null,
  wordsChecked: false,
  confidence: null,
  model: 'diarized',
  tier: 'diarized',
  hidden: null,
  hiddenAs: null,
  audioUrl: '/a',
  source: 'm',
  cluster: null,
});

/**
 * Through the real router with `withComponentInputBinding()`, as in
 * app.config.ts. Without `?q` the router sets the input to undefined,
 * overriding its default; untransformed, that once showed "undefined" in the
 * box and made the search throw.
 */
describe('Search (router integration)', () => {
  async function start(url: string) {
    TestBed.configureTestingModule({
      providers: [
        provideZonelessChangeDetection(),
        provideRouter([{ path: 'search', component: Search }], withComponentInputBinding()),
        provideHttpClient(),
        provideHttpClientTesting(),
      ],
    });
    const harness = await RouterTestingHarness.create();
    await harness.navigateByUrl(url, Search);
    const http = TestBed.inject(HttpTestingController);
    return { harness, http };
  }

  const settle = () => new Promise((resolve) => setTimeout(resolve, 250)); // past debounce

  it('opens without ?q: empty box, no error, no request', async () => {
    const { harness, http } = await start('/search');
    await settle();
    harness.detectChanges();
    const el = harness.routeNativeElement!;
    const box = el.querySelector<HTMLInputElement>('input[type=search]');
    expect(box?.value).toBe('');
    expect(el.textContent).not.toContain('Search failed');
    http.expectNone((r) => r.url.startsWith('/api/search'));
    http.verify();
  });

  it('opens with ?q=iets: box pre-filled, one FTS request fires', async () => {
    const { harness, http } = await start('/search?q=iets');
    await settle();
    harness.detectChanges();
    const el = harness.routeNativeElement!;
    const box = el.querySelector<HTMLInputElement>('input[type=search]');
    expect(box?.value).toBe('iets');
    const req = http.expectOne((r) => r.url.startsWith('/api/search') && r.url.includes('q=iets'));
    req.flush({ items: [] });
    http.verify();
  });

  it.each([
    [3, '3 result(s)'],
    [200, 'The newest 200 results'],
  ])('says of %i matches: %s', async (matches, said) => {
    const { harness, http } = await start('/search?q=today');
    await settle();
    harness.detectChanges();
    http
      .expectOne((r) => r.url.startsWith('/api/search'))
      .flush({ items: Array.from({ length: matches }, (_, id) => match(id)) });
    await harness.fixture.whenStable();
    harness.detectChanges();
    expect(harness.routeNativeElement!.querySelector('.hint')?.textContent).toBe(said);
  });
});
