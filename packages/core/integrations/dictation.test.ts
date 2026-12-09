import { describe, expect, test } from 'bun:test';
import { joinTranscript, parseSampleRate } from './dictation';

describe('joinTranscript', () => {
  test('appends the interim segment to the finals', () => {
    expect(joinTranscript(['Hola,', 'qué tal'], 'cómo')).toBe('Hola, qué tal cómo');
  });
  test('skips empty pieces', () => {
    expect(joinTranscript([], '')).toBe('');
    expect(joinTranscript(['uno'], ' ')).toBe('uno');
  });
});

describe('parseSampleRate', () => {
  test('keeps a valid device rate', () => {
    expect(parseSampleRate('48000')).toBe(48_000);
  });
  test('falls back to 16 kHz on garbage or out-of-range values', () => {
    expect(parseSampleRate(null)).toBe(16_000);
    expect(parseSampleRate('abc')).toBe(16_000);
    expect(parseSampleRate('100')).toBe(16_000);
    expect(parseSampleRate('44100.5')).toBe(16_000);
  });
});
