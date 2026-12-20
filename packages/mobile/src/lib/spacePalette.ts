/**
 * Space colours, taken from the desktop app (`packages/native/src/spaces.rs`):
 * the same swatch tints the same project on both. The light accents are a
 * step darker than the desktop's, because here they also colour small text.
 */
export type Swatch =
  | 'violet'
  | 'emerald'
  | 'amber'
  | 'rose'
  | 'sky'
  | 'red'
  | 'slate';

export const SWATCHES: readonly { readonly id: Swatch; readonly label: string; readonly hex: string }[] = [
  { id: 'emerald', label: 'Emerald', hex: '#10b981' },
  { id: 'sky', label: 'Sky', hex: '#0ea5e9' },
  { id: 'violet', label: 'Violet', hex: '#8b7cf6' },
  { id: 'rose', label: 'Rose', hex: '#f43f5e' },
  { id: 'red', label: 'Crimson', hex: '#f87171' },
  { id: 'amber', label: 'Amber', hex: '#f59e0b' },
  { id: 'slate', label: 'Slate', hex: '#94a3b8' },
];

/** Order the desktop hands colours out in to projects that have none. */
const FALLBACK: readonly Swatch[] = ['violet', 'emerald', 'amber', 'rose', 'sky', 'red'];

export interface SpacePalette {
  /** Diagonal gradient of the shell. */
  readonly from: string;
  readonly to: string;
  /** Fills: the selected pill, the `+`, the send button. */
  readonly accent: string;
  /** A tone deep enough for a white icon, on both themes. */
  readonly solid: string;
  /** The accent as text or a thin icon on the shell. */
  readonly accentInk: string;
  /** What goes on top of a solid accent. */
  readonly onAccent: string;
  /** Your bubble, over the chat card. */
  readonly bubble: string;
}

type Triple = readonly [string, string, string];

const DARK: Record<Swatch | 'none', Triple> = {
  none: ['#14151b', '#0d0e12', '#8b7cf6'],
  violet: ['#1e1638', '#0e0f17', '#8b7cf6'],
  emerald: ['#0d2821', '#0c1314', '#10b981'],
  amber: ['#2c1e10', '#131110', '#f59e0b'],
  rose: ['#2e1420', '#131015', '#f43f5e'],
  sky: ['#0f253a', '#0d1218', '#0ea5e9'],
  red: ['#2e1416', '#131012', '#f87171'],
  slate: ['#1d2029', '#0f1015', '#94a3b8'],
};
const LIGHT: Record<Swatch | 'none', Triple> = {
  none: ['#e5e4ec', '#eeedf2', '#6d4fe0'],
  violet: ['#e0daf8', '#edeaf6', '#6d4fe0'],
  emerald: ['#d0efe4', '#e8f2ee', '#0b7d5c'],
  amber: ['#f7e6cb', '#f3ede3', '#a1600a'],
  rose: ['#f8d8e2', '#f3e8ec', '#c81e46'],
  sky: ['#d1e9fa', '#e7eff6', '#0873ab'],
  red: ['#f8dada', '#f3e8e8', '#c03a3a'],
  slate: ['#dfe2ec', '#eceef3', '#505f75'],
};

function channels(hex: string): [number, number, number] {
  return [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16)) as [number, number, number];
}

/** `#rrggbb` of `top` painted at `alpha` over `base`. */
export function mixHex(base: string, top: string, alpha: number): string {
  const a = channels(base);
  const b = channels(top);
  return `#${a
    .map((value, i) =>
      Math.round(value + (b[i]! - value) * alpha)
        .toString(16)
        .padStart(2, '0'),
    )
    .join('')}`;
}

export function withAlpha(hex: string, alpha: number): string {
  const [r, g, b] = channels(hex);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

/** `null` is the Inbox: every project at once, so no colour of its own. */
export function paletteFor(swatch: Swatch | null, dark: boolean): SpacePalette {
  const [from, to, accent] = (dark ? DARK : LIGHT)[swatch ?? 'none'];
  const [r, g, b] = channels(accent);
  return {
    from,
    to,
    accent,
    solid: LIGHT[swatch ?? 'none'][2],
    accentInk: dark ? mixHex(accent, '#ffffff', 0.32) : accent,
    onAccent: r * 0.3 + g * 0.59 + b * 0.11 > 118 ? '#0b0f0e' : '#ffffff',
    bubble: mixHex(dark ? '#0b0c0e' : '#ffffff', accent, dark ? 0.24 : 0.15),
  };
}

/** A project's colour name on the desktop, as one of the swatches. */
export function toSwatch(color: string | null | undefined): Swatch | null {
  switch (color) {
    case 'violet':
    case 'purple':
    case 'indigo':
      return 'violet';
    case 'emerald':
    case 'green':
    case 'teal':
      return 'emerald';
    case 'amber':
    case 'yellow':
    case 'orange':
      return 'amber';
    case 'rose':
    case 'pink':
      return 'rose';
    case 'sky':
    case 'blue':
    case 'cyan':
      return 'sky';
    case 'red':
    case 'crimson':
      return 'red';
    case 'slate':
    case 'gray':
    case 'zinc':
      return 'slate';
    default:
      return null;
  }
}

export function fallbackSwatch(index: number): Swatch {
  return FALLBACK[index % FALLBACK.length]!;
}
