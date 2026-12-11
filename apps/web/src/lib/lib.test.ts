import { describe, expect, it } from 'vitest';
import { DEFAULT_OPTIONS, effectiveOptions } from './options';
import { formatBytes, formatDuration } from './format';

describe('effectiveOptions (cermin aturan backend)', () => {
  it('default: subtitle terjemahan aktif, tanpa dubbing', () => {
    expect(effectiveOptions(DEFAULT_OPTIONS).playback_mode).toBe('subtitled');
  });
  it('dubbing aktif -> mode dubbed', () => {
    expect(effectiveOptions({ ...DEFAULT_OPTIONS, dubbing_enabled: true }).playback_mode).toBe('dubbed');
  });
  it('terjemahan mati mematikan dubbing efektif tanpa mengubah preferensi', () => {
    const pref = { ...DEFAULT_OPTIONS, translation_enabled: false, dubbing_enabled: true };
    const eff = effectiveOptions(pref);
    expect(eff.dubbing_enabled).toBe(false);
    expect(eff.subtitle_mode).toBe('original');
    expect(eff.playback_mode).toBe('original');
    expect(pref.dubbing_enabled).toBe(true);
  });
  it('subtitle off + tanpa dubbing -> original', () => {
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
