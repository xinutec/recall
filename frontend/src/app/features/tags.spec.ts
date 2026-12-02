import { TestBed } from '@angular/core/testing';
import { provideZonelessChangeDetection } from '@angular/core';
import { HttpErrorResponse, provideHttpClient } from '@angular/common/http';
import { provideHttpClientTesting } from '@angular/common/http/testing';
import { MatSnackBar } from '@angular/material/snack-bar';
import { of, throwError } from 'rxjs';
import { vi } from 'vitest';

import { Tags } from './tags';
import { RecallApi } from '../recall-api';
import { Tag, TagRequest } from '../models';

function setup(createError: unknown = null) {
  const open = vi.fn();
  const createTag = vi.fn((body: TagRequest) =>
    createError ? throwError(() => createError) : of({ id: 9, sessions: 0, ...body }),
  );
  const updateTag = vi.fn((id: number, body: TagRequest) => of({ id, sessions: 0, ...body }));
  const deleteTag = vi.fn(() => of({ ok: true }));
  TestBed.configureTestingModule({
    providers: [
      provideZonelessChangeDetection(),
      provideHttpClient(),
      provideHttpClientTesting(),
      { provide: RecallApi, useValue: { createTag, updateTag, deleteTag } },
      { provide: MatSnackBar, useValue: { open } },
    ],
  });
  const fixture = TestBed.createComponent(Tags);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any -- the component's private state, reached in a test
  const c = fixture.componentInstance as any;
  return { c, open, createTag, updateTag, deleteTag };
}

const work: Tag = { id: 1, name: 'work', color: '0e8a16', description: 'day job', sessions: 3 };

describe('Tags', () => {
  it('makes a tag with the name, description and colour picked', () => {
    const { c, createTag } = setup();
    c.startNew();
    c.setName('  Budget ');
    c.setDescription('money talk');
    c.pick('d93f0b');

    c.save();

    expect(createTag).toHaveBeenCalledWith({
      name: 'Budget',
      color: 'd93f0b',
      description: 'money talk',
    });
    expect(c.draft()).toBeNull();
  });

  it('a colour typed in any spelling is kept as six digits, and a half-typed one blocks saving', () => {
    const { c, createTag } = setup();
    c.startNew();
    c.setName('budget');

    c.colorText.set('#1F8');
    expect(c.valid()).toBe(false);
    c.save();
    expect(createTag).not.toHaveBeenCalled();

    c.colorText.set('#1F883D');
    c.save();
    expect(createTag.mock.calls[0][0].color).toBe('1f883d');
  });

  it('says a name is taken rather than that saving failed', () => {
    const { c, open } = setup(new HttpErrorResponse({ status: 409 }));
    c.startNew();
    c.setName('work');
    c.save();
    expect(open.mock.calls[0][0]).toBe('You already have a tag called “work”');
    expect(c.draft()).not.toBeNull(); // kept for another try
  });

  it('edits a tag in place', () => {
    const { c, updateTag } = setup();
    c.startEdit(work);
    c.setName('Day job');
    c.save();
    expect(updateTag).toHaveBeenCalledWith(1, {
      name: 'Day job',
      color: '0e8a16',
      description: 'day job',
    });
  });

  it('deletes only after the second tap', () => {
    const { c, deleteTag } = setup();
    c.askDelete(1);
    expect(deleteTag).not.toHaveBeenCalled();
    c.confirmDelete(work);
    expect(deleteTag).toHaveBeenCalledWith(1);
    expect(c.confirmingId()).toBeNull();
  });

  it('says how many sessions carry a tag', () => {
    const { c } = setup();
    expect(c.usage(work)).toBe('On 3 sessions');
    expect(c.usage({ ...work, sessions: 1 })).toBe('On 1 session');
    expect(c.usage({ ...work, sessions: 0 })).toBe('On no sessions');
  });
});
