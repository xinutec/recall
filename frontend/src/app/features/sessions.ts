import { ChangeDetectionStrategy, Component, computed, inject, signal } from '@angular/core';
import { HttpErrorResponse, httpResource } from '@angular/common/http';
import { Router } from '@angular/router';
import { MatCardModule } from '@angular/material/card';
import { MatDividerModule } from '@angular/material/divider';
import { MatButtonModule } from '@angular/material/button';
import { RouterLink } from '@angular/router';
import { MatChipsModule } from '@angular/material/chips';
import { MatIconModule } from '@angular/material/icon';
import { MatMenuModule } from '@angular/material/menu';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatSnackBar } from '@angular/material/snack-bar';

import { Session, SessionList, Tag, TagList } from '../models';
import { RecallApi } from '../recall-api';
import { dayLabel, timeOfDay } from '../format';
import { failed } from '../shared/notice';
import { tagStyle } from '../shared/tag-colors';
import { settled } from '../shared/settled';

/** The languages a session can be pinned to; '' leaves it to the model. */
export const LANGUAGES: readonly { code: string; label: string }[] = [
  { code: '', label: 'Automatic' },
  { code: 'nl', label: 'Dutch' },
  { code: 'en', label: 'English' },
];

/** A language code's label; an unknown or absent code is the model's guess. */
export function languageLabel(code: string | null | undefined): string {
  return LANGUAGES.find((l) => l.code === (code ?? ''))?.label ?? 'Automatic';
}

/** The same tags in the same order; absent is never the same. */
function sameIds(a: readonly number[] | undefined, b: readonly number[]): boolean {
  return a?.length === b.length && a.every((id, i) => id === b[i]);
}

/** The sessions carrying every one of `ids`; none picked is all. */
export function withTags(items: readonly Session[], ids: readonly number[]): Session[] {
  return items.filter((s) => ids.every((id) => s.tags.some((t) => t.id === id)));
}

/** Uploaded recordings, such as appointments: upload, open, rename, tag, re-diarize, delete. */
@Component({
  selector: 'app-sessions',
  imports: [
    MatCardModule,
    MatDividerModule,
    MatButtonModule,
    MatChipsModule,
    MatIconModule,
    MatMenuModule,
    MatFormFieldModule,
    MatInputModule,
    MatProgressBarModule,
    RouterLink,
  ],
  templateUrl: './sessions.html',
  styleUrl: './sessions.scss',
  changeDetection: ChangeDetectionStrategy.OnPush,
})
export class Sessions {
  private readonly api = inject(RecallApi);
  private readonly router = inject(Router);
  private readonly snack = inject(MatSnackBar);

  protected readonly data = httpResource<SessionList>(() => '/api/sessions');
  protected readonly items = computed(() => settled(this.data)?.items ?? []);
  protected readonly empty = computed(() => !this.items().length && !this.data.isLoading());

  /** The asker's tags, for the filter and each session's menu. */
  protected readonly catalog = httpResource<TagList>(() => '/api/tags');
  protected readonly tags = computed(() => settled(this.catalog)?.items ?? []);
  /** Only tags some session carries filter anything. */
  protected readonly inUse = computed(() => this.tags().filter((t) => t.sessions > 0));
  /** The filter chips picked. */
  protected readonly selected = signal<number[]>([]);
  /** Those still in use: one taken off its last session has no chip to unpick. */
  protected readonly picked = computed(() =>
    this.selected().filter((id) => this.inUse().some((t) => t.id === id)),
  );
  protected readonly shown = computed(() => withTags(this.items(), this.picked()));
  protected readonly tagStyle = tagStyle;

  protected readonly uploading = signal(false);
  /** The language the next upload is pinned to; '' is the model's guess. */
  protected readonly uploadLanguage = signal('');
  protected readonly languages = LANGUAGES;
  protected readonly languageLabel = languageLabel;
  protected readonly editingId = signal<string | null>(null);
  protected readonly editTitle = signal('');
  // Delete takes two taps.
  protected readonly confirmingId = signal<string | null>(null);

  protected readonly day = dayLabel;
  protected readonly time = timeOfDay;

  /** "58 turns", and the pinned language after it: "58 turns · Dutch". */
  protected countText(s: Session): string {
    const turns = `${s.turnCount} ${s.turnCount === 1 ? 'turn' : 'turns'}`;
    return s.language ? `${turns} · ${languageLabel(s.language)}` : turns;
  }

  protected open(id: string): void {
    void this.router.navigate(['/sessions', id]);
  }

  /** Upload the picked file, dated by its last-modified time: when it was recorded. */
  protected onFile(input: HTMLInputElement): void {
    const file = input.files?.[0];
    input.value = ''; // let the same file be re-picked after an error
    if (!file) {
      return;
    }
    this.uploading.set(true);
    const start = new Date(file.lastModified).toISOString();
    this.api.createSession(file, start, this.uploadLanguage()).subscribe({
      next: (s: Session) => {
        this.uploading.set(false);
        this.data.reload();
        this.snack.open(`Uploaded “${s.title}” — transcribing…`, undefined, { duration: 4000 });
      },
      error: (err: unknown) => {
        this.uploading.set(false);
        const deleted = err instanceof HttpErrorResponse && err.status === 410;
        this.snack.open(
          deleted ? 'That recording was deleted, and a deletion is final' : 'Upload failed',
          'Dismiss',
          { duration: 5000 },
        );
      },
    });
  }

  protected startEdit(item: Session): void {
    this.confirmingId.set(null);
    this.editingId.set(item.id);
    this.editTitle.set(item.title);
  }

  protected cancelEdit(): void {
    this.editingId.set(null);
  }

  protected saveEdit(id: string): void {
    const title = this.editTitle().trim();
    if (!title) {
      return;
    }
    this.api.renameSession(id, title).subscribe({
      next: () => {
        this.editingId.set(null);
        this.data.reload();
      },
      error: () => failed(this.snack, 'Could not rename'),
    });
  }

  /**
   * Each session's tags as the last ticks left them, ahead of the server: the menu
   * stays open for several ticks, and each must build on the one before.
   */
  private readonly ticked = signal<ReadonlyMap<string, readonly number[]>>(new Map());
  /** Sessions with a write in flight; one at a time, so they land in order. */
  private readonly writing = new Set<string>();

  private tagIds(s: Session): readonly number[] {
    return this.ticked().get(s.id) ?? s.tags.map((t) => t.id);
  }

  protected hasTag(s: Session, tag: Tag): boolean {
    return this.tagIds(s).includes(tag.id);
  }

  /** Put `tag` on `s`, or take it off, at once. */
  protected toggleTag(s: Session, tag: Tag): void {
    const ids = this.tagIds(s);
    const next = ids.includes(tag.id) ? ids.filter((id) => id !== tag.id) : [...ids, tag.id];
    this.ticked.update((now) => new Map(now).set(s.id, next));
    this.write(s.id);
  }

  /** Send `id`'s ticked tags; a write already in flight sends the latest when it lands. */
  private write(id: string): void {
    const ids = this.ticked().get(id);
    if (!ids || this.writing.has(id)) return;
    this.writing.add(id);
    this.api.setSessionTags(id, [...ids]).subscribe({
      next: () => {
        this.writing.delete(id);
        // Ticked again while this was in flight: send what is there now.
        if (!sameIds(this.ticked().get(id), ids)) {
          this.write(id);
          return;
        }
        this.data.reload();
        this.catalog.reload();
      },
      error: () => {
        this.writing.delete(id);
        // Back to what the server has.
        this.ticked.update((now) => {
          const left = new Map(now);
          left.delete(id);
          return left;
        });
        failed(this.snack, 'Could not change the tags');
      },
    });
  }

  protected rediarize(id: string): void {
    this.api.rediarizeSession(id).subscribe({
      next: () =>
        this.snack.open('Re-diarize queued — runs while recording is paused', undefined, {
          duration: 4000,
        }),
      error: () => failed(this.snack, 'Could not queue re-diarize'),
    });
  }

  /** Pin a session's language and transcribe it again; '' unpins it. */
  protected setLanguage(id: string, code: string): void {
    this.api.setSessionLanguage(id, code || null).subscribe({
      next: () => {
        this.data.reload();
        this.snack.open(`Transcribing again — ${languageLabel(code)}`, undefined, {
          duration: 4000,
        });
      },
      error: () => failed(this.snack, 'Could not change the language'),
    });
  }

  protected askDelete(id: string): void {
    this.editingId.set(null);
    this.confirmingId.set(id);
  }

  protected cancelDelete(): void {
    this.confirmingId.set(null);
  }

  protected confirmDelete(id: string): void {
    this.api.deleteSession(id).subscribe({
      next: () => {
        this.confirmingId.set(null);
        this.data.reload();
        this.snack.open('Session deleted', undefined, { duration: 2500 });
      },
      error: () => failed(this.snack, 'Could not delete'),
    });
  }
}
