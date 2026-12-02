/** GitHub's label colours: what the picker offers first. */
export const PALETTE: readonly string[] = [
  'b60205',
  'd93f0b',
  'fbca04',
  '0e8a16',
  '006b75',
  '1d76db',
  '0052cc',
  '5319e7',
  'e99695',
  'f9d0c4',
  'fef2c0',
  'c2e0c6',
  'bfdadc',
  'c5def5',
  'bfd4f2',
  'd4c5f9',
];

/** Six hex digits, lower case, or null: the server's `tags::Color`. */
export function parseColor(raw: string): string | null {
  const hex = raw.trim().replace(/^#/, '').toLowerCase();
  return /^[0-9a-f]{6}$/.test(hex) ? hex : null;
}

/** Black or white, whichever reads on `hex` (perceived brightness, as GitHub does). */
export function textOn(hex: string): string {
  const [r, g, b] = [0, 2, 4].map((i) => parseInt(hex.slice(i, i + 2), 16));
  return (r * 299 + g * 587 + b * 114) / 1000 > 150 ? '#1f2328' : '#ffffff';
}

/** A Material chip in the tag's colour, selected or not. */
export function tagStyle(hex: string): Record<string, string> {
  const fill = `#${hex}`;
  const text = textOn(hex);
  return {
    '--mat-chip-elevated-container-color': fill,
    '--mat-chip-elevated-selected-container-color': fill,
    '--mat-chip-flat-selected-container-color': fill,
    '--mat-chip-label-text-color': text,
    '--mat-chip-selected-label-text-color': text,
    '--mat-chip-with-icon-icon-color': text,
    '--mat-chip-with-icon-selected-icon-color': text,
    '--mat-chip-outline-color': 'transparent',
  };
}

/** A palette colour other than `not`, for a new tag. */
export function anotherColor(not: string, pick: () => number = Math.random): string {
  const others = PALETTE.filter((c) => c !== not);
  return others[Math.floor(pick() * others.length) % others.length];
}
