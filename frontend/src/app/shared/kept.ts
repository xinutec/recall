import { HttpResourceRef, httpResource } from '@angular/common/http';
import { Signal, computed, resource } from '@angular/core';

import { settled } from './settled';

/**
 * The copy of `url` the service worker last kept, read straight from its
 * cache: there in milliseconds, while the fresh one takes the network's time.
 * Undefined when there is none, or no cache to read.
 */
export async function lastCopy<T>(url: string): Promise<T | undefined> {
  if (typeof caches === 'undefined') return undefined;
  const hit = await caches.match(new URL(url, location.origin).href);
  if (!hit?.ok) return undefined;
  try {
    // eslint-disable-next-line @typescript-eslint/no-unsafe-type-assertion -- the same unchecked shape httpResource gives the fresh copy
    return (await hit.json()) as T;
  } catch {
    return undefined;
  }
}

/** A read that shows its last kept copy while the fresh one loads. */
export interface KeptRead<T> {
  /** The fresh value, else the last kept copy until it arrives. */
  readonly value: Signal<T | undefined>;
  /** The kept copy is showing: read it, but change nothing in it, since its
   * lines may have been rendered again since. */
  readonly stale: Signal<boolean>;
  readonly isLoading: Signal<boolean>;
  readonly error: Signal<unknown>;
  reload(): void;
}

/** [httpResource] for `url`, with its last kept copy shown while it loads. */
export function kept<T>(url: () => string | undefined): KeptRead<T> {
  const fresh: HttpResourceRef<T | undefined> = httpResource<T>(url);
  const copy = resource({ params: url, loader: ({ params }) => lastCopy<T>(params) });
  const value = computed(() => settled(fresh) ?? settled(copy));
  return {
    value,
    stale: computed(() => settled(fresh) === undefined && settled(copy) !== undefined),
    isLoading: fresh.isLoading,
    error: fresh.error,
    reload: () => fresh.reload(),
  };
}
