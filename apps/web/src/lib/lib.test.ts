import { describe, expect, it } from 'vitest';
import { DEFAULT_OPTIONS, effectiveOptions } from './options';
import { formatBytes, formatDuration } from './format';

describe('effectiveOptions (cermin aturan backend)', () => {
  it('default: subtitle terjemahan aktif', () => {
    expect(effectiveOptions(DEFAULT_OPTIONS).playback_mode).toBe('subtitled');
  });
  it('tidak ada saklar dubbing di opsi bawaan maupun efektif', () => {
    expect(DEFAULT_OPTIONS).not.toHaveProperty('dubbing_enabled');
    expect(effectiveOptions(DEFAULT_OPTIONS)).not.toHaveProperty('dubbing_enabled');
  });
  it('terjemahan mati membuat subtitle terjemahan tidak efektif tanpa mengubah preferensi', () => {
    const pref = { ...DEFAULT_OPTIONS, translation_enabled: false };
    const eff = effectiveOptions(pref);
    expect(eff.subtitle_mode).toBe('original');
    expect(eff.playback_mode).toBe('original');
    expect(pref.subtitle_mode).toBe('both');
  });
  it('subtitle off -> original', () => {
    expect(effectiveOptions({ ...DEFAULT_OPTIONS, subtitle_mode: 'off' }).playback_mode).toBe('original');
  });
});

describe('format', () => {
  it('durasi', () => {
    expect(formatDuration(65)).toBe('1:05');
    expect(formatDuration(3725)).toBe('1:02:05');
    expect(formatDuration(null)).toBe('—');
  });
  it('ukuran', () => {
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(1536)).toBe('1.5 KB');
    expect(formatBytes(5 * 1024 ** 3)).toBe('5.0 GB');
  });
});
