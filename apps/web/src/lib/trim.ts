import type { MediaRecord, TrimMode } from '../types';

export const TRIM_MODE_LABEL: Record<TrimMode, string> = {
  trim_only: 'Potong saja',
  trim_transcribe: 'Potong + transkripsi',
  trim_transcribe_translate: 'Potong + transkripsi + terjemahan',
};

export const TRIM_MODES = Object.keys(TRIM_MODE_LABEL) as TrimMode[];

/** Label jam dari milidetik: 10:00 atau 1:05:00. */
export function formatClockMs(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return '—';
  const total = Math.floor(ms / 1000);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}` : `${m}:${String(s).padStart(2, '0')}`;
}

/** Ketik waktu mm:ss atau jj:mm:ss (detik/menit 0–59). Null bila tidak valid. */
export function parseClockInput(raw: string): number | null {
  const text = raw.trim();
  const match = /^(?:(\d{1,3}):)?(\d{1,3}):([0-5]\d)$/.exec(text);
  if (!match) return null;
  const hours = match[1] ? Number(match[1]) : 0;
  const minutes = Number(match[2]);
  const seconds = Number(match[3]);
  if (match[1] && minutes > 59) return null;
  return ((hours * 60 + minutes) * 60 + seconds) * 1000;
}

export function validateTrimRange(startMs: number, endMs: number, durationMs: number | null): string | null {
  if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || startMs < 0) return 'Waktu mulai tidak valid.';
  if (endMs <= startMs) return 'Waktu selesai harus sesudah waktu mulai.';
  if (endMs - startMs < 1000) return 'Potongan minimal 1 detik.';
  if (durationMs !== null && Number.isFinite(durationMs)) {
    if (startMs >= durationMs) return 'Waktu mulai berada di luar durasi video.';
    if (endMs > durationMs + 1000) return 'Waktu selesai melewati durasi video.';
  }
  return null;
}

export function clipLabel(rec: MediaRecord): string | null {
  if (!rec.clip) return null;
  return `Potongan ${formatClockMs(rec.clip.start_ms)}–${formatClockMs(rec.clip.end_ms)}`;
}

export function trimRangeLabel(startMs: number, endMs: number): string {
  return `${formatClockMs(startMs)}–${formatClockMs(endMs)}`;
}
