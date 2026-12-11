import { describe, expect, it } from 'vitest';
import { activeSegmentIndex, formatTimecode, originalSubtitleVisible, seekTime } from './transcript';

const segs = [{ start: 0 }, { start: 3 }, { start: 6.5 }, { start: 10 }];

describe('transcript helpers', () => {
  it('timecode', () => {
    expect(formatTimecode(0)).toBe('0:00');
    expect(formatTimecode(75.9)).toBe('1:15');
    expect(formatTimecode(3725)).toBe('1:02:05');
    expect(formatTimecode(-4)).toBe('0:00');
  });

  it('segmen aktif (pencarian biner)', () => {
    expect(activeSegmentIndex(segs, 0)).toBe(0);
    expect(activeSegmentIndex(segs, 2.99)).toBe(0);
    expect(activeSegmentIndex(segs, 3)).toBe(1);
    expect(activeSegmentIndex(segs, 8)).toBe(2); // jeda: tetap segmen sebelumnya
    expect(activeSegmentIndex(segs, 999)).toBe(3);
    expect(activeSegmentIndex([{ start: 5 }], 1)).toBe(-1);
    expect(activeSegmentIndex([], 1)).toBe(-1);
  });

  it('lompat mendarat sedikit setelah awal segmen, tetap di segmen yang sama', () => {
    expect(seekTime(6)).toBeGreaterThan(6);
    expect(activeSegmentIndex(segs, seekTime(6.5))).toBe(2);
    expect(activeSegmentIndex(segs, seekTime(0))).toBe(0);
  });

  it('subtitle asli mengikuti mode', () => {
    expect(originalSubtitleVisible('original')).toBe(true);
    expect(originalSubtitleVisible('both')).toBe(true);
    expect(originalSubtitleVisible('translated')).toBe(false);
    expect(originalSubtitleVisible('off')).toBe(false);
  });
});
