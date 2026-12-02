import { ChangeDetectionStrategy, Component, computed, inject, signal } from '@angular/core';
import { HttpErrorResponse, httpResource } from '@angular/common/http';
import { Router } from '@angular/router';
import { MatCardModule } from '@angular/material/card';
import { MatButtonModule } from '@angular/material/button';
import { MatAutocompleteModule } from '@angular/material/autocomplete';
import { MatChipInputEvent, MatChipsModule } from '@angular/material/chips';
import { MatIconModule } from '@angular/material/icon';
import { MatMenuModule } from '@angular/material/menu';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatInputModule } from '@angular/material/input';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatSnackBar } from '@angular/material/snack-bar';

import { Session, SessionList } from '../models';
import { RecallApi } from '../recall-api';
import { dayLabel, timeOfDay } from '../format';
import { failed } from '../shared/notice';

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

/** A tag as the server keeps it: trimmed, inner spaces one each. */
export function cleanTag(raw: string): string {
  return raw.trim().split(/\s+/).join(' ');
}

function same(a: string, b: string): boolean {
  return a.toLowerCase() === b.toLowerCase();
}

/** Every tag in use, once whatever its case, alphabetical. */
export function tagsIn(items: readonly Session[]): string[] {
  const out: string[] = [];
  for (const tag of items.flatMap((s) => s.tags)) {
    if (!out.some((t) => same(t, tag))) out.push(tag);
  }
  return out.sort((a, b) => a.localeCompare(b, undefined, { sensitivity: 'base' }));
}

/** The sessions carrying every one of `selected`; none selected is all. */
export function withTags(items: readonly Session[], selected: readonly string[]): Session[] {
  return items.filter((s) => selected.every((want) => s.tags.some((t) => same(t, want))));
}

/** Uploaded recordings, such as appointments: upload, open, rename, tag, re-diarize, delete. */
@Component({
  selector: 'app-sessions',
  imports: [
    MatAutocompleteModule,
    MatCardModule,
    MatButtonModule,
    MatChipsModule,
    MatIconModule,
    MatMenuModule,
    MatFormFieldModule,
    MatInputModule,
    MatProgressBarModule,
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
  protected readonly items = computed(() => this.data.value()?.items ?? []);
  protected readonly empty = computed(() => !this.items().length && !this.data.isLoading());

  /** The filter chips picked. */
  protected readonly selected = signal<string[]>([]);
  protected readonly allTags = computed(() => tagsIn(this.items()));
  /** Those still in use: one retagged away has no chip to unpick. */
  protected readonly picked = computed(() =>
    this.selected().filter((t) => this.allTags().includes(t)),
  );
  protected readonly shown = computed(() => withTags(this.items(), this.picked()));
  protected readonly taggingId = signal<string | null>(null);
  protected readonly draftTags = signal<string[]>([]);
  protected readonly tagText = signal('');
  /** Tags already in use that the draft lacks and the typed text matches. */
  protected readonly suggestions = computed(() => {
    const typed = this.tagText().trim().toLowerCase();
    const draft = this.draftTags();
    return this.allTags().filter(
      (t) => !draft.some((d) => same(d, t)) && t.toLowerCase().includes(typed),
    );
  });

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
    this.taggingId.set(null);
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

  protected startTagging(item: Session): void {
    this.editingId.set(null);
    this.confirmingId.set(null);
    this.taggingId.set(item.id);
    this.draftTags.set([...item.tags]);
    this.tagText.set('');
  }

  protected cancelTagging(): void {
    this.taggingId.set(null);
  }

  /** Add a typed or picked tag to the draft, once whatever its case. */
  protected addTag(raw: string): void {
    const tag = cleanTag(raw);
    this.tagText.set('');
    if (tag && !this.draftTags().some((t) => same(t, tag))) {
      this.draftTags.update((now) => [...now, tag]);
    }
  }

  protected onTagInput(event: MatChipInputEvent): void {
    this.addTag(event.value);
    event.chipInput.clear();
  }

  protected removeTag(tag: string): void {
    this.draftTags.update((now) => now.filter((t) => t !== tag));
  }

  /** Save the draft, including words typed but not yet added. */
  protected saveTags(id: string): void {
    this.addTag(this.tagText());
    this.api.setSessionTags(id, this.draftTags()).subscribe({
      next: () => {
        this.taggingId.set(null);
        this.data.reload();
      },
      error: () => failed(this.snack, 'Could not save the tags'),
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
    this.taggingId.set(null);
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
