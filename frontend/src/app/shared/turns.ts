import {
  ChangeDetectionStrategy,
  Component,
  computed,
  inject,
  input,
  OnDestroy,
  output,
  signal,
} from '@angular/core';
import { MatButtonModule } from '@angular/material/button';
import { MatIconModule } from '@angular/material/icon';
import { MatSnackBar } from '@angular/material/snack-bar';
import { Sheets } from '@xinutec/ui-scaffold';

import { Moment, Transcript } from '../models';
import { RecallApi } from '../recall-api';
import { timeOfDay, timeOfDaySeconds } from '../format';
import { LineSheet, LineSheetData, LineSheetResult } from './line-sheet';
import { Player } from './player';
import { failed } from './notice';
import { undiarized } from './tier';

/** Consecutive turns shown under one speaker. Each turn stays its own tap target. */
export interface Run {
  readonly key: number;
  readonly speaker: string;
  readonly confirmed: boolean;
  /** Voice-match strength of an unconfirmed guess, else null. */
  readonly guess: number | null;
  readonly start: string;
  readonly turns: readonly Transcript[];
}

/** Who a turn is shown as: a confirmed name, then a guessed one, then the
 * session's "Voice N" for its cluster. */
export function speakerOf(
  t: Transcript,
  voiceNames: ReadonlyMap<string, string>,
): { name: string; confirmed: boolean } {
  if (t.speaker) return { name: t.speaker.name, confirmed: t.speaker.kind === 'named' };
  const voice = t.cluster ? voiceNames.get(t.cluster) : undefined;
  return { name: voice ?? 'unknown', confirmed: false };
}

/** The name a person gave this line, if any. */
function named(t: Transcript): string | null {
  return t.speaker?.kind === 'named' ? t.speaker.name : null;
}

export function runsOf(
  turns: readonly Transcript[],
  voiceNames: ReadonlyMap<string, string> = new Map(),
): Run[] {
  const out: (Omit<Run, 'turns'> & { turns: Transcript[] })[] = [];
  for (const t of turns) {
    const { name, confirmed } = speakerOf(t, voiceNames);
    const last = out.at(-1);
    if (last?.speaker === name && last.confirmed === confirmed) {
      last.turns.push(t);
    } else {
      const guess = t.speaker?.kind === 'guessed' ? t.speaker.score : null;
      out.push({ key: t.id, speaker: name, confirmed, guess, start: t.start, turns: [t] });
    }
  }
  return out;
}

/** What the list shows, in order: speaker paragraphs, and stretches a person
 * excluded, each folded into one row with its undo. */
export type Block =
  | { readonly kind: 'run'; readonly run: Run }
  | {
      readonly kind: 'excluded';
      readonly key: number;
      readonly from: string;
      readonly to: string;
      /** One of its lines: undoing it takes back the whole stretch. */
      readonly line: Transcript;
    };

export function blocksOf(
  turns: readonly Transcript[],
  voiceNames: ReadonlyMap<string, string> = new Map(),
): Block[] {
  const out: Block[] = [];
  let pending: Transcript[] = [];
  const flush = (): void => {
    for (const run of runsOf(pending, voiceNames)) out.push({ kind: 'run', run });
    pending = [];
  };
  for (const t of turns) {
    if (t.hiddenAs !== 'excluded') {
      pending.push(t);
      continue;
    }
    const last = out.at(-1);
    if (!pending.length && last?.kind === 'excluded') {
      out[out.length - 1] = { ...last, to: t.end };
    } else {
      flush();
      out.push({ kind: 'excluded', key: t.id, from: t.start, to: t.end, line: t });
    }
  }
  flush();
  return out;
}

/** Whether `t` can end a stretch that starts at `from`: the same recording,
 * and not before it. */
export function canEnd(from: Transcript, t: Transcript): boolean {
  return (
    t.source === from.source &&
    (t.start > from.start || (t.start === from.start && t.id >= from.id))
  );
}

/** One per speaker, deep on the light page and pale on the dark one. */
const COLOURS = [
  'light-dark(#1967d2, #8ab4f8)',
  'light-dark(#a05a00, #fbbc04)',
  'light-dark(#188038, #81c995)',
  'light-dark(#c5221f, #f28b82)',
  'light-dark(#8430ce, #c58af9)',
  'light-dark(#007b83, #78d9ec)',
  'light-dark(#b80672, #ff8bcb)',
];

/** A stretch of turns as speaker paragraphs. Tapping a line opens its sheet. */
@Component({
  selector: 'app-turns',
  imports: [MatButtonModule, MatIconModule],
  templateUrl: './turns.html',
  styleUrl: './turns.scss',
  changeDetection: ChangeDetectionStrategy.OnPush,
})
export class Turns implements OnDestroy {
  readonly moments = input.required<readonly Moment[]>();
  /** Names to offer when nobody in these turns has one yet. */
  readonly roster = input<readonly string[]>([]);
  /** A line to mark, as one opened from a search result. */
  readonly focus = input<number | null>(null);
  /** Cluster to "Voice N", for a session's unnamed voices. */
  readonly voiceNames = input<ReadonlyMap<string, string>>(new Map());
  /** A kept copy showing while the fresh one loads: its lines may have been
   * rendered again since, so nothing is changed through them. */
  readonly readOnly = input(false);
  /** A write landed; the parent refetches. */
  readonly changed = output();

  // Through the scaffold: the phone's back gesture closes the sheet, not the page.
  private readonly sheet = inject(Sheets);
  private readonly snack = inject(MatSnackBar);
  private readonly api = inject(RecallApi);
  protected readonly player = inject(Player);
  protected readonly clock = timeOfDaySeconds;
  protected readonly minute = timeOfDay;

  protected readonly turns = computed(() => this.moments().map((m) => m.primary));
  protected readonly blocks = computed(() => blocksOf(this.turns(), this.voiceNames()));
  /** The paragraphs alone, for the speakers' colours. */
  protected readonly runs = computed(() =>
    this.blocks().flatMap((b) => (b.kind === 'run' ? [b.run] : [])),
  );

  private readonly momentOf = computed(() => {
    const out = new Map<number, Moment>();
    for (const m of this.moments()) out.set(m.primary.id, m);
    return out;
  });

  /** Names to offer: everyone named in these turns, else the roster. */
  protected readonly palette = computed(() => {
    const names: string[] = [];
    for (const t of this.turns()) {
      if (t.speaker && !names.includes(t.speaker.name)) names.push(t.speaker.name);
    }
    return names.length ? names : [...this.roster()];
  });

  private readonly colours = computed(() => {
    const out = new Map<string, string>();
    for (const run of this.runs()) {
      if (run.speaker !== 'unknown' && !out.has(run.speaker)) {
        out.set(run.speaker, COLOURS[out.size % COLOURS.length]);
      }
    }
    return out;
  });

  protected colourFor(speaker: string): string {
    return this.colours().get(speaker) ?? 'var(--mat-sys-on-surface-variant)';
  }

  protected pct(value: number): string {
    return `${Math.round(value * 100)}%`;
  }

  /** The other mics' versions of this line: its moment's, one line each. */
  protected alternates(t: Transcript): readonly Transcript[] {
    return this.momentOf().get(t.id)?.alternates ?? [];
  }

  /** A person named this line, and named another mic's version of it someone
   * else. A machine guess that differs from a person's name is not a finding:
   * the person's name is the answer. */
  protected disputed(t: Transcript): boolean {
    return !!named(t) && this.alternates(t).some((a) => !!named(a) && named(a) !== named(t));
  }

  /** No speaker separation yet: shown grey, still editable. */
  protected provisional(t: Transcript): boolean {
    return undiarized(t.tier);
  }

  // --- playback

  protected togglePlay(run: Run): void {
    const first = run.turns[0];
    const last = run.turns[run.turns.length - 1];
    const span = `/api/audio-span?from_id=${first.id}&to_id=${last.id}`;
    const each = run.turns.map((t) => this.player.clip(t.audioUrl));
    this.player.toggle(`run:${run.key}`, this.player.clip(span), each);
  }

  ngOnDestroy(): void {
    // Stop only this view's clip: the timeline shows several views at once.
    const id = Number(this.player.playing()?.split(':')[1]);
    const mine = this.moments().some((m) => [m.primary, ...m.alternates].some((t) => t.id === id));
    if (mine) this.player.stop();
  }

  // --- excluding a stretch

  /** A stretch's times: to the minute, or to the second within one minute. */
  protected stretch(from: string, to: string): string {
    const [a, b] = [this.minute(from), this.minute(to)];
    return a === b ? `${this.clock(from)}–${this.clock(to)}` : `${a}–${b}`;
  }

  /** A stretch being picked: its first line, then its last once tapped. */
  protected readonly excluding = signal<{ from: Transcript; to: Transcript | null } | null>(null);
  protected readonly excludeBusy = signal(false);

  /** Whether `t` falls in the stretch being picked, to mark it. */
  protected inStretch(t: Transcript): boolean {
    const x = this.excluding();
    if (!x) return false;
    const end = x.to ?? x.from;
    return canEnd(x.from, t) && canEnd(t, end);
  }

  private pickEnd(t: Transcript): void {
    const x = this.excluding();
    if (!x) return;
    if (!canEnd(x.from, t)) {
      this.snack.open('Pick a later line of the same recording', 'OK', { duration: 4000 });
      return;
    }
    this.excluding.set({ from: x.from, to: t });
  }

  protected confirmExclude(): void {
    const x = this.excluding();
    if (!x?.to || this.excludeBusy()) return;
    this.excludeBusy.set(true);
    this.api.exclude(x.from.id, x.to.id).subscribe({
      next: () => {
        this.excludeBusy.set(false);
        this.excluding.set(null);
        this.changed.emit();
      },
      error: () => {
        this.excludeBusy.set(false);
        failed(this.snack, 'Could not exclude, try again');
      },
    });
  }

  protected cancelExclude(): void {
    this.excluding.set(null);
  }

  protected undoExclude(line: Transcript): void {
    if (this.readOnly()) return;
    this.api.undoExclude(line.id).subscribe({
      next: () => this.changed.emit(),
      error: () => failed(this.snack, 'Could not undo'),
    });
  }

  // --- a line

  /** The line whose sheet is open, marked in the text. */
  protected readonly selected = signal<number | null>(null);

  protected openLine(t: Transcript): void {
    if (this.readOnly()) {
      this.snack.open('Still loading the newest copy — try again in a moment', undefined, {
        duration: 3000,
      });
      return;
    }
    if (this.excluding()) {
      this.pickEnd(t);
      return;
    }
    const { name, confirmed } = speakerOf(t, this.voiceNames());
    const known = [...new Set([...this.palette(), ...this.roster()])];
    const data: LineSheetData = {
      turn: t,
      speaker: name,
      confirmed,
      names: this.palette(),
      known,
      alternates: this.alternates(t),
    };
    this.selected.set(t.id);
    this.sheet
      .open<LineSheet, LineSheetData, LineSheetResult>(LineSheet, { data })
      .afterDismissed()
      .subscribe((result) => {
        this.selected.set(null);
        if (result === 'excludeFrom') {
          this.excluding.set({ from: t, to: null });
          return;
        }
        if (result) this.changed.emit();
        if (result === 'hidden') this.offerUndo(t);
      });
  }

  private offerUndo(t: Transcript): void {
    this.snack
      .open('Line hidden', 'Undo', { duration: 8000 })
      .onAction()
      .subscribe(() => {
        this.api.undoNoSpeech(t.id).subscribe({
          next: () => this.changed.emit(),
          error: () => failed(this.snack, 'Could not undo'),
        });
      });
  }
}
