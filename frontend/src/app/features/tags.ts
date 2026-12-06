import { ChangeDetectionStrategy, Component, computed, inject, signal } from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import { HttpErrorResponse, httpResource } from '@angular/common/http';
import { MatButtonModule } from '@angular/material/button';
import { MatCardModule } from '@angular/material/card';
import { MatChipsModule } from '@angular/material/chips';
import { MatFormFieldModule } from '@angular/material/form-field';
import { MatIconModule } from '@angular/material/icon';
import { MatInputModule } from '@angular/material/input';
import { MatProgressBarModule } from '@angular/material/progress-bar';
import { MatSnackBar } from '@angular/material/snack-bar';

import { Tag, TagList } from '../models';
import { RecallApi } from '../recall-api';
import { failed } from '../shared/notice';
import { PALETTE, anotherColor, parseColor, tagStyle } from '../shared/tag-colors';
import { settled } from '../shared/settled';

/** What the form edits: a new tag (`id` null) or an existing one. */
interface Draft {
  id: number | null;
  name: string;
  description: string;
  color: string;
}

/** The tags sessions are marked with: made, renamed, recoloured and removed here. */
@Component({
  selector: 'app-tags',
  imports: [
    MatButtonModule,
    MatCardModule,
    MatChipsModule,
    MatFormFieldModule,
    MatIconModule,
    MatInputModule,
    MatProgressBarModule,
    NgTemplateOutlet,
  ],
  templateUrl: './tags.html',
  styleUrl: './tags.scss',
  changeDetection: ChangeDetectionStrategy.OnPush,
})
export class Tags {
  private readonly api = inject(RecallApi);
  private readonly snack = inject(MatSnackBar);

  protected readonly data = httpResource<TagList>(() => '/api/tags');
  protected readonly items = computed(() => settled(this.data)?.items ?? []);
  protected readonly palette = PALETTE;
  protected readonly tagStyle = tagStyle;

  protected readonly draft = signal<Draft | null>(null);
  /** The colour field's text, which may not be a colour yet. */
  protected readonly colorText = signal('');
  protected readonly confirmingId = signal<number | null>(null);
  protected readonly saving = signal(false);

  /** The draft's colour if the field holds one, else the last good one. */
  protected readonly color = computed(
    () => parseColor(this.colorText()) ?? this.draft()?.color ?? PALETTE[0],
  );
  protected readonly valid = computed(
    () => !!this.draft()?.name.trim() && parseColor(this.colorText()) !== null,
  );

  protected startNew(): void {
    const color = anotherColor('');
    this.confirmingId.set(null);
    this.draft.set({ id: null, name: '', description: '', color });
    this.colorText.set(color);
  }

  protected startEdit(tag: Tag): void {
    this.confirmingId.set(null);
    this.draft.set({ id: tag.id, name: tag.name, description: tag.description, color: tag.color });
    this.colorText.set(tag.color);
  }

  protected cancel(): void {
    this.draft.set(null);
  }

  protected setName(name: string): void {
    this.draft.update((d) => d && { ...d, name });
  }

  protected setDescription(description: string): void {
    this.draft.update((d) => d && { ...d, description });
  }

  protected pick(color: string): void {
    this.colorText.set(color);
    this.draft.update((d) => d && { ...d, color });
  }

  protected shuffle(): void {
    this.pick(anotherColor(this.color()));
  }

  protected save(): void {
    const d = this.draft();
    if (!d || !this.valid()) {
      return;
    }
    const body = { name: d.name.trim(), color: this.color(), description: d.description.trim() };
    this.saving.set(true);
    const call = d.id === null ? this.api.createTag(body) : this.api.updateTag(d.id, body);
    call.subscribe({
      next: () => {
        this.saving.set(false);
        this.draft.set(null);
        this.data.reload();
      },
      error: (err: unknown) => {
        this.saving.set(false);
        const taken = err instanceof HttpErrorResponse && err.status === 409;
        failed(
          this.snack,
          taken ? `You already have a tag called “${body.name}”` : 'Could not save',
        );
      },
    });
  }

  protected askDelete(id: number): void {
    this.draft.set(null);
    this.confirmingId.set(id);
  }

  protected confirmDelete(tag: Tag): void {
    this.api.deleteTag(tag.id).subscribe({
      next: () => {
        this.confirmingId.set(null);
        this.data.reload();
      },
      error: () => failed(this.snack, 'Could not delete'),
    });
  }

  /** "On 3 sessions", or that none carries it. */
  protected usage(tag: Tag): string {
    if (tag.sessions === 0) return 'On no sessions';
    return `On ${tag.sessions} ${tag.sessions === 1 ? 'session' : 'sessions'}`;
  }
}
