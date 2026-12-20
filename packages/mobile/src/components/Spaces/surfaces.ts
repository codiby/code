/** Translucent layers over a Space's gradient, the desktop's values. */
const DARK = {
  tile: 'rgba(255, 255, 255, 0.067)',
  edge: 'rgba(255, 255, 255, 0.09)',
  press: 'rgba(255, 255, 255, 0.11)',
  divider: 'rgba(255, 255, 255, 0.09)',
} as const;
const LIGHT = {
  tile: 'rgba(255, 255, 255, 0.55)',
  edge: 'rgba(24, 24, 34, 0.09)',
  press: 'rgba(255, 255, 255, 0.85)',
  divider: 'rgba(24, 24, 34, 0.11)',
} as const;

export function surfaces(dark: boolean) {
  return dark ? DARK : LIGHT;
}

export const DOT = {
  working: '#3ccf8e',
  waiting: '#e3a33b',
  unread: '#3ccf8e',
} as const;
