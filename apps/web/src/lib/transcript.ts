import type { Segment, SubtitleMode } from '../types';

/** m:ss atau h:mm:ss. */
export function formatTimecode(secs: number): string {
  const t = Math.max(0, Math.floor(secs));
  const h = Math.floor(t / 3600);
  const m = Math.floor((t % 3600) / 60);
  const s = t % 60;
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}` : `${m}:${String(s).padStart(2, '0')}`;
}

/**
 * Indeks segmen yang sedang diucapkan pada waktu `t` (pencarian biner; segmen terurut menurut start).
 * Di antara dua segmen (jeda) tetap mengembalikan segmen sebelumnya; sebelum segmen pertama -1.
 */
export function activeSegmentIndex(segments: Pick<Segment, 'start'>[], t: number): number {
  let lo = 0;
  let hi = segments.length - 1;
  let ans = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (segments[mid].start <= t) {
      ans = mid;
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return ans;
}

/**
 * Waktu tujuan saat melompat ke awal segmen. Digeser 10 ms agar tidak mendarat tepat di batas:
 * Chrome menganggap akhir cue inklusif setelah seek, sehingga cue sebelumnya ikut tampil.
 */
export const SEEK_EPSILON = 0.01;
export const seekTime = (segmentStart: number): number => segmentStart + SEEK_EPSILON;

/**
 * Subtitle bahasa asli tampil pada mode "asli" dan "asli + terjemahan".
 * (Subtitle terjemahan menyusul di v0.4.)
 */
export function originalSubtitleVisible(mode: SubtitleMode): boolean {
  return mode === 'original' || mode === 'both';
}
