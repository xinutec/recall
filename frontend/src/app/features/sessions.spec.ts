import { TestBed } from '@angular/core/testing';
import { provideZonelessChangeDetection } from '@angular/core';
import { HttpErrorResponse, provideHttpClient } from '@angular/common/http';
import { provideHttpClientTesting } from '@angular/common/http/testing';
import { Router } from '@angular/router';
import { MatSnackBar } from '@angular/material/snack-bar';
import { Subject, of, throwError } from 'rxjs';
import { vi } from 'vitest';

import { Sessions, withTags } from './sessions';
import { Session, SessionTag, Tag } from '../models';
import { RecallApi } from '../recall-api';

function setup(createOk = true, failure: Error = new Error('network')) {
  const navigate = vi.fn();
  const open = vi.fn();
  const createSession = vi.fn((...args: [File, string, string?]) => {
    void args;
    return createOk
      ? of({ id: 'meeting-20260703-1420', title: 'Meeting 2026-07-03 14:20' })
      : throwError(() => failure);
  });
  const renameSession = vi.fn(() => of({ ok: true }));
  const deleteSession = vi.fn(() => of({ ok: true }));
  const rediarizeSession = vi.fn(() => of({ ok: true }));
  const setSessionLanguage = vi.fn(() => of({ ok: true }));
  const setSessionTags = vi.fn((...args: [string, number[]]) => {
    void args;
    return of({ ok: true });
  });
  TestBed.configureTestingModule({
    providers: [
      provideZonelessChangeDetection(),
      provideHttpClient(),
      provideHttpClientTesting(),
      { provide: Router, useValue: { navigate } },
      {
        provide: RecallApi,
        useValue: {
          createSession,
          renameSession,
          deleteSession,
          rediarizeSession,
          setSessionLanguage,
          setSessionTags,
        },
      },
      { provide: MatSnackBar, useValue: { open } },
    ],
  });
  const fixture = TestBed.createComponent(Sessions);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any -- the component's private state, reached in a test
  const c = fixture.componentInstance as any;
  return {
    fixture,
    c,
    navigate,
    open,
    createSession,
    renameSession,
    deleteSession,
    rediarizeSession,
    setSessionLanguage,
    setSessionTags,
  };
}

function tag(id: number, name: string): Tag {
  return { id, name, color: '0e8a16', description: '', sessions: 1 };
}

function session(id: string, tags: Tag[]): Session {
  const on: SessionTag[] = tags.map(({ id, name, color }) => ({ id, name, color }));
  return {
    id,
    title: id,
    start: '',
    end: '',
    turnCount: 0,
    speakers: [],
    language: null,
    tags: on,
  };
}

function fileInput(file: File | null): HTMLInputElement {
  return {
    files: file ? [file] : [],
    value: 'x',
  } as unknown as HTMLInputElement;
}

describe('Sessions', () => {
  it('uploads a picked file with its last-modified time as the start', () => {
    const { c, createSession } = setup();
    const file = new File(['audio'], 'appointment.mp3', {
      type: 'audio/mpeg',
      lastModified: Date.UTC(2026, 6, 3, 13, 20, 0), // 2026-07-03 14:20 BST
    });

    c.onFile(fileInput(file));

    expect(createSession).toHaveBeenCalledTimes(1);
    const [sent, start] = createSession.mock.calls[0];
    expect(sent).toBe(file);
    expect(start).toBe(new Date(file.lastModified).toISOString());
    expect(c.uploading()).toBe(false); // cleared on success
  });

  it('ignores an empty pick and clears the failed-upload flag', () => {
    const { c, createSession, open } = setup(false);
    c.onFile(fileInput(null));
    expect(createSession).not.toHaveBeenCalled();

    const file = new File(['a'], 'x.mp3', { type: 'audio/mpeg' });
    c.onFile(fileInput(file));
    expect(c.uploading()).toBe(false); // error path resets the spinner
    expect(open).toHaveBeenCalled(); // and reports the failure
  });

  it('says a deleted recording stays deleted, not that the upload failed', () => {
    const { c, open } = setup(false, new HttpErrorResponse({ status: 410 }));

    c.onFile(fileInput(new File(['a'], 'x.mp3', { type: 'audio/mpeg' })));

    expect(open.mock.calls[0][0]).toBe('That recording was deleted, and a deletion is final');
  });

  it('rename only fires with a non-empty title, then closes the editor', () => {
    const { c, renameSession } = setup();
    c.startEdit({ id: 'meeting-1', title: 'old' });
    expect(c.editingId()).toBe('meeting-1');

    c.editTitle.set('   ');
    c.saveEdit('meeting-1');
    expect(renameSession).not.toHaveBeenCalled(); // blank rejected

    c.editTitle.set('Neuro clinic');
    c.saveEdit('meeting-1');
    expect(renameSession).toHaveBeenCalledWith('meeting-1', 'Neuro clinic');
    expect(c.editingId()).toBeNull();
  });

  it('delete is two-step: confirm required before the API is hit', () => {
    const { c, deleteSession } = setup();
    c.askDelete('meeting-1');
    expect(c.confirmingId()).toBe('meeting-1');
    expect(deleteSession).not.toHaveBeenCalled(); // not on the first tap

    c.confirmDelete('meeting-1');
    expect(deleteSession).toHaveBeenCalledWith('meeting-1');
    expect(c.confirmingId()).toBeNull();
  });

  it('uploads with the chosen language, and with none by default', () => {
    const { c, createSession } = setup();
    const file = new File(['a'], 'x.mp3', { type: 'audio/mpeg' });
    c.onFile(fileInput(file));
    expect(createSession.mock.calls[0][2]).toBe('');

    c.uploadLanguage.set('nl');
    c.onFile(fileInput(file));
    expect(createSession.mock.calls[1][2]).toBe('nl');
  });

  it('pins a session language, and Automatic unpins it', () => {
    const { c, setSessionLanguage } = setup();
    c.setLanguage('meeting-1', 'nl');
    expect(setSessionLanguage).toHaveBeenCalledWith('meeting-1', 'nl');
    c.setLanguage('meeting-1', '');
    expect(setSessionLanguage).toHaveBeenLastCalledWith('meeting-1', null);
  });

  it('shows a pinned language after the turn count, and nothing when guessed', () => {
    const { c } = setup();
    expect(c.countText({ turnCount: 58, language: 'nl' })).toBe('58 turns · Dutch');
    expect(c.countText({ turnCount: 1, language: null })).toBe('1 turn');
  });

  it('re-diarize queues without navigating away', () => {
    const { c, rediarizeSession, navigate } = setup();
    c.rediarize('meeting-1');
    expect(rediarizeSession).toHaveBeenCalledWith('meeting-1');
    expect(navigate).not.toHaveBeenCalled();
  });

  const work = tag(1, 'work');
  const budget = tag(2, 'budget');

  it('narrows to sessions carrying every picked tag, and shows all with none picked', () => {
    const items = [session('a', [work, budget]), session('b', [work]), session('c', [])];
    expect(withTags(items, []).map((s) => s.id)).toEqual(['a', 'b', 'c']);
    expect(withTags(items, [1]).map((s) => s.id)).toEqual(['a', 'b']);
    expect(withTags(items, [1, 2]).map((s) => s.id)).toEqual(['a']);
  });

  it('a picked tag no session carries any more stops filtering', () => {
    const { c } = setup();
    c.selected.set([1]);
    expect(c.picked()).toEqual([]); // no tag is loaded, so none is in use
  });

  it('ticking a tag puts it on, and ticking it again takes it off', () => {
    const { c, setSessionTags } = setup();
    c.toggleTag(session('meeting-1', [work]), budget);
    expect(setSessionTags).toHaveBeenLastCalledWith('meeting-1', [1, 2]);
    c.toggleTag(session('meeting-1', [work, budget]), work);
    expect(setSessionTags).toHaveBeenLastCalledWith('meeting-1', [2]);
  });

  it('two ticks in a row both stick, and each shows at once, before the server answers', () => {
    const { c, setSessionTags } = setup();
    const answers: Subject<{ ok: boolean }>[] = [];
    setSessionTags.mockImplementation(() => {
      const answer = new Subject<{ ok: boolean }>();
      answers.push(answer);
      return answer;
    });
    const s = session('meeting-1', []);

    c.toggleTag(s, work);
    expect(c.hasTag(s, work)).toBe(true); // ticked before any answer
    c.toggleTag(s, budget); // the list has not reloaded: `s` still has no tags

    expect(setSessionTags).toHaveBeenCalledTimes(1); // one write at a time
    answers[0].next({ ok: true });
    answers[0].complete();
    expect(setSessionTags).toHaveBeenLastCalledWith('meeting-1', [1, 2]);
    expect(c.hasTag(s, budget)).toBe(true);
  });

  it('a refused change goes back to what the server has', () => {
    const { c, setSessionTags, open } = setup();
    setSessionTags.mockImplementation(() => throwError(() => new Error('down')));
    const s = session('meeting-1', [work]);

    c.toggleTag(s, work);

    expect(c.hasTag(s, work)).toBe(true);
    expect(open).toHaveBeenCalled();
  });
});
