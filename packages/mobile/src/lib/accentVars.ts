/* eslint-disable no-bitwise -- hex → canales RGB */
import { vars } from 'nativewind';

import type { SpacePalette } from './spacePalette';

const channels = (hex: string) => {
  const n = parseInt(hex.slice(1), 16);
  return `${(n >> 16) & 255} ${(n >> 8) & 255} ${n & 255}`;
};

/**
 * Repaints the named colours of `theme.palette.js` for one subtree, so a
 * conversation wears its Space's colour without touching every component.
 */
export function accentVarsOf(palette: SpacePalette, dark: boolean) {
  const accent = channels(palette.accent);
  const ink = channels(palette.accentInk);
  return vars({
    '--bg-accent': accent,
    '--border-accent': accent,
    '--text-accent': ink,
    '--text-on-accent': channels(palette.onAccent),
    '--bg-bubble': channels(palette.bubble),
    '--text-on-bubble': channels(dark ? '#eef1f4' : '#0d0f12'),
  });
}
