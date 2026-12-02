import { PALETTE, anotherColor, parseColor, tagStyle, textOn } from './tag-colors';

describe('tag colours', () => {
  it('reads a colour as the server keeps it', () => {
    expect(parseColor(' #1F883D ')).toBe('1f883d');
    expect(parseColor('1f883')).toBeNull();
    expect(parseColor('zzzzzz')).toBeNull();
  });

  it('writes dark on a light tag and white on a dark one', () => {
    expect(textOn('fef2c0')).toBe('#1f2328');
    expect(textOn('b60205')).toBe('#ffffff');
    expect(textOn('000000')).toBe('#ffffff');
  });

  it('colours a chip, selected or not', () => {
    const style = tagStyle('0e8a16');
    expect(style['--mat-chip-elevated-container-color']).toBe('#0e8a16');
    expect(style['--mat-chip-elevated-selected-container-color']).toBe('#0e8a16');
    expect(style['--mat-chip-label-text-color']).toBe('#ffffff');
  });

  it('offers a palette colour other than the current one', () => {
    for (const pick of [0, 0.5, 0.999]) {
      const next = anotherColor(PALETTE[0], () => pick);
      expect(PALETTE).toContain(next);
      expect(next).not.toBe(PALETTE[0]);
    }
  });
});
