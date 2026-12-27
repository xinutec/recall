import {
  ChangeDetectionStrategy,
  Component,
  computed,
  effect,
  inject,
  input,
  signal,
} from '@angular/core';
import { httpResource } from '@angular/common/http';
import { ActivatedRoute, Router } from '@angular/router';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatIconModule } from '@angular/material/icon';

import { TranscriptList } from '../models';
import { TranscriptCard } from '../shared/transcript-card';
import { settled } from '../shared/settled';

const SEARCH_DEBOUNCE_MS = 200;

/** The most matches one search shows, the newest. */
const MOST = 200;

/** Full-text search across all transcripts (`/api/search`). */
@Component({
  selector: 'app-search',
  imports: [
    MatFormFieldModule,
    MatInputModule,
    MatProgressBarModule,
    MatIconModule,
    TranscriptCard,
  ],
  templateUrl: './search.html',
  styleUrl: './search.scss',
  changeDetection: ChangeDetectionStrategy.OnPush,
})
export class Search {
  private readonly router = inject(Router);
  private readonly route = inject(ActivatedRoute);

  /** The query, from the URL. Absent arrives as undefined, overriding the
   * default. */
  readonly q = input('', { transform: (value: string | undefined) => value ?? '' });
  protected readonly query = signal('');

  constructor() {
    effect(() => this.query.set(this.q()));
    effect((onCleanup) => {
      const value = this.query();
      const timer = setTimeout(() => this.settledQuery.set(value), SEARCH_DEBOUNCE_MS);
      onCleanup(() => clearTimeout(timer));
    });
  }

  /** Typing goes into the URL, replacing the history entry. */
  protected onInput(value: string): void {
    this.query.set(value);
    void this.router.navigate([], {
      relativeTo: this.route,
      queryParams: { q: value || null },
      replaceUrl: true,
    });
  }

  // `query`, debounced: one search when typing pauses, not one per key.
  private readonly settledQuery = signal('');
  protected readonly trimmed = computed(() => this.settledQuery().trim());
  protected readonly trimmedLength = computed(() => this.trimmed().length);

  protected readonly results = httpResource<TranscriptList>(() => {
    const q = this.trimmed();
    if (q.length < 2) {
      return undefined;
    }
    const params = new URLSearchParams({ q, limit: `${MOST}` });
    return `/api/search?${params.toString()}`;
  });

  protected readonly items = computed(() => settled(this.results)?.items ?? []);
  /** What the list holds; a full one leaves the older matches out. */
  protected readonly found = computed(() => {
    const n = this.items().length;
    return n < MOST ? `${n} result(s)` : `The newest ${n} results`;
  });
}
