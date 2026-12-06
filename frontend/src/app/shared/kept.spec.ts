import { TestBed } from '@angular/core/testing';
import { Injector, provideZonelessChangeDetection, runInInjectionContext } from '@angular/core';
import { provideHttpClient } from '@angular/common/http';
import { HttpTestingController, provideHttpClientTesting } from '@angular/common/http/testing';

import { kept, lastCopy } from './kept';

/** A service worker cache holding `stored`, by URL. */
function cachesWith(stored: Record<string, unknown>): void {
  Object.assign(globalThis, {
    caches: {
      match: (url: string) => {
        const path = new URL(url).pathname + new URL(url).search;
        return Promise.resolve(path in stored ? Response.json(stored[path]) : undefined);
      },
    },
  });
}

function setup() {
  TestBed.configureTestingModule({
    providers: [provideZonelessChangeDetection(), provideHttpClient(), provideHttpClientTesting()],
  });
  return {
    ctrl: TestBed.inject(HttpTestingController),
    make: <T>(url: string) =>
      runInInjectionContext(TestBed.inject(Injector), () => kept<T>(() => url)),
  };
}

/** Let the resources run: the cache read is a promise, the fresh one a flush. */
async function settle(): Promise<void> {
  TestBed.tick();
  await new Promise((r) => setTimeout(r, 0));
  TestBed.tick();
}

afterEach(() => {
  Reflect.deleteProperty(globalThis, 'caches');
});

describe('kept', () => {
  it('shows the kept copy while the fresh one loads, then the fresh one', async () => {
    cachesWith({ '/api/sessions': { items: ['old'] } });
    const { ctrl, make } = setup();
    const data = make<{ items: string[] }>('/api/sessions');
    await settle();

    expect(data.value()).toEqual({ items: ['old'] });
    expect(data.stale()).toBe(true);
    expect(data.isLoading()).toBe(true);

    ctrl.expectOne('/api/sessions').flush({ items: ['new'] });
    await settle();
    expect(data.value()).toEqual({ items: ['new'] });
    expect(data.stale()).toBe(false);
  });

  it('with no copy kept, shows nothing until the fresh one, and is never stale', async () => {
    cachesWith({});
    const { ctrl, make } = setup();
    const data = make<{ items: string[] }>('/api/sessions');
    await settle();

    expect(data.value()).toBeUndefined();
    expect(data.stale()).toBe(false);
    ctrl.expectOne('/api/sessions').flush({ items: ['new'] });
    await settle();
    expect(data.value()).toEqual({ items: ['new'] });
  });

  it('reads no copy where there is no cache', async () => {
    expect(await lastCopy('/api/sessions')).toBeUndefined();
  });
});
