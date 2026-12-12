import type { EffectiveOptions, Job, MediaRecord, SubtitleMode, TranslationInfo, TranslationStatus } from '../types';
import { isActiveJob } from '../types';
import { languageLabel } from './options';
import { api } from '../services/api';

export interface SubtitleTrackPlan {
  src: string;
  lang: string;
  label: string;
}

export interface SubtitlePlan {
  track: SubtitleTrackPlan | null;
  /** Penjelasan singkat bila yang tampil berbeda dari yang dipilih. */
  note: string | null;
}

/** Ringkasan terjemahan untuk bahasa tujuan (null bila belum ada hasil yang bisa ditampilkan). */
export function translationFor(rec: MediaRecord, target: string): TranslationInfo | null {
  const t = rec.translations.find((x) => x.target_language === target);
  return t && t.translated_count > 0 ? t : null;
}

/**
 * Menentukan track subtitle pemutar dari mode efektif video.
 * - Subtitle asli tidak bergantung pada terjemahan (tetap tampil meski translation OFF).
 * - Subtitle terjemahan hanya muncul bila hasilnya ada.
 * - "Asli + terjemahan" tanpa hasil jatuh ke subtitle asli.
 */
export function planSubtitle(rec: MediaRecord, eff: Pick<EffectiveOptions, 'subtitle_mode' | 'target_language' | 'translation_enabled'>): SubtitlePlan {
  const mode: SubtitleMode = eff.subtitle_mode;
  if (!rec.transcript || mode === 'off') return { track: null, note: null };
  const original: SubtitleTrackPlan = { src: api.transcriptUrl(rec.id, 'vtt'), lang: rec.transcript.language, label: languageLabel(rec.transcript.language) };
  if (mode === 'original') return { track: original, note: null };
  const tr = eff.translation_enabled ? translationFor(rec, eff.target_language) : null;
  if (!tr) {
    return {
      track: mode === 'both' ? original : null,
      note: eff.translation_enabled ? `Terjemahan ke ${languageLabel(eff.target_language)} belum tersedia.${mode === 'both' ? ' Menampilkan subtitle asli.' : ''}` : null,
    };
  }
  const label = mode === 'both' ? `${languageLabel(original.lang)} + ${languageLabel(tr.target_language)}` : languageLabel(tr.target_language);
  return { track: { src: api.subtitleUrl(rec.id, 'vtt', mode, tr.target_language, tr.updated_at), lang: mode === 'both' ? original.lang : tr.target_language, label }, note: null };
}

export interface Availability {
  canStart: boolean;
  /** Alasan (bahasa pengguna) mengapa tombol terjemah tidak aktif. */
  reason: string | null;
}

/** Kapan tombol "Terjemahkan" boleh aktif. Backend tetap memvalidasi ulang. */
export function translateAvailability(args: {
  rec: MediaRecord;
  eff: Pick<EffectiveOptions, 'translation_enabled' | 'source_language' | 'target_language'>;
  provider: TranslationStatus | null;
  job: Job | undefined;
}): Availability {
  const { rec, eff, provider, job } = args;
  if (!eff.translation_enabled) return { canStart: false, reason: 'Terjemahan dimatikan untuk video ini.' };
  if (!rec.transcript) return { canStart: false, reason: 'Buat transkrip dulu; terjemahan memakai transkrip sebagai bahan.' };
  if (!provider) return { canStart: false, reason: 'Memeriksa provider terjemahan…' };
  if (!provider.configured) return { canStart: false, reason: provider.reason ?? 'Provider terjemahan belum dikonfigurasi.' };
  if (!provider.available) return { canStart: false, reason: provider.reason ?? 'Provider terjemahan tidak dapat dijangkau.' };
  const source = eff.source_language === 'auto' ? rec.transcript.language : eff.source_language;
  if (source === eff.target_language) return { canStart: false, reason: 'Bahasa sumber dan tujuan sama.' };
  if (job && isActiveJob(job)) return { canStart: false, reason: null };
  return { canStart: true, reason: null };
}

/** Ringkasan satu baris hasil terjemahan untuk UI. */
export function translationSummary(t: TranslationInfo): string {
  const base = `${t.translated_count} dari ${t.segment_count} segmen diterjemahkan ke ${languageLabel(t.target_language)} (${t.provider})`;
  return t.failed_count > 0 ? `${base}, ${t.failed_count} gagal` : base;
}

export const isTerminal = (j: Job | undefined): boolean => !!j && (j.status === 'succeeded' || j.status === 'failed' || j.status === 'cancelled');
