import type { EffectiveOptions, Job, MediaRecord, SubtitleMode, Translation, TranslationInfo, TranslationStatus } from '../types';
import { isActiveJob } from '../types';
import { languageLabel, sourceLabel } from './options';
import { assessChain, chainDownReason, effectiveRefs, segmentProvenance, translationEligible, type Provenance } from './providers';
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
  /** Alasan (bahasa pengguna) mengapa tombol tidak aktif. */
  reason: string | null;
  /** Penjelasan rantai bila pekerjaan tetap bisa dimulai lewat cadangan. */
  note?: string | null;
}

/** Cermin `options::valid_language` backend, untuk bahasa transkrip yang tidak dikenal. */
const validLanguage = (tag: string): boolean => {
  const [primary, ...rest] = tag.split('-');
  return !!primary && primary.length >= 2 && primary.length <= 3 && /^[A-Za-z]+$/.test(primary) && rest.every((x) => x.length >= 2 && x.length <= 8 && /^[A-Za-z0-9]+$/.test(x)) && tag.length <= 16;
};

/** Cermin `translate::resolve_source`: otomatis mengikuti bahasa transkrip bila kode itu sah. */
export function resolveSourceLanguage(setting: string, transcriptLanguage: string): string {
  const s = setting.trim().toLowerCase();
  if (s !== 'auto') return s;
  const t = transcriptLanguage.trim().toLowerCase();
  return validLanguage(t) ? t : 'auto';
}

/**
 * Kapan tombol "Terjemahkan" boleh aktif (v0.6: sadar rantai). Cukup ada satu
 * provider yang layak untuk pasangan bahasa ini DAN sehat; provider utama
 * yang mati atau tidak mendukung bahasanya tidak memblokir selama cadangan
 * sehat, dan itu dikatakan lewat `note`. Backend tetap memvalidasi ulang —
 * termasuk hasil lengkap yang masih segar, yang ringkasan metadata di sini
 * tidak dapat membuktikannya, jadi tidak ditebak di UI.
 */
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
  if (!provider.configured || provider.providers.length === 0) return { canStart: false, reason: provider.reason ?? 'Provider terjemahan belum dikonfigurasi.' };
  const source = resolveSourceLanguage(eff.source_language, rec.transcript.language);
  if (source !== 'auto' && source === eff.target_language) return { canStart: false, reason: 'Bahasa sumber dan tujuan sama.' };
  const chain = assessChain(provider.providers, (info) => translationEligible(info, source, eff.target_language));
  if (chain.eligible.length === 0) {
    const noAuto = source === 'auto' && !provider.providers.some((n) => n.provider.supports_auto_detect);
    return {
      canStart: false,
      reason: noAuto
        ? 'Tidak ada provider terjemahan yang mendukung deteksi bahasa otomatis; pilih bahasa sumber.'
        : `Provider terjemahan yang terkonfigurasi tidak mendukung ${sourceLabel(source)} ke ${languageLabel(eff.target_language)}.`,
    };
  }
  if (!chain.usable) return { canStart: false, reason: chainDownReason(chain.eligible, provider.reason ?? 'Provider terjemahan tidak dapat dijangkau.') };
  if (job && isActiveJob(job)) return { canStart: false, reason: null };
  return { canStart: true, reason: null, note: chain.note };
}

/** Penghasil segmen terjemahan yang berhasil, dari manifest terkonfirmasi (bukan kepala berkas). */
export function translationProvenance(t: Translation): Provenance[] {
  return segmentProvenance(
    t.segments.filter((s) => s.status === 'ok').map((s) => s.provider),
    effectiveRefs(t.providers, t.provider),
  );
}

/**
 * Ringkasan satu baris hasil terjemahan. Bila manifestnya ada, provider yang
 * disebut adalah penghasil segmennya yang sebenarnya; tanpa itu hanya id
 * utama kepala berkas yang dikenal.
 */
export function translationSummary(t: TranslationInfo, manifest?: Translation | null): string {
  const producers = manifest && manifest.target_language === t.target_language ? translationProvenance(manifest) : [];
  const who = producers.length > 0 ? producers.map((p) => p.id).join(' + ') : t.provider;
  const base = `${t.translated_count} dari ${t.segment_count} segmen diterjemahkan ke ${languageLabel(t.target_language)} (${who})`;
  return t.failed_count > 0 ? `${base}, ${t.failed_count} gagal` : base;
}

export const isTerminal = (j: Job | undefined): boolean => !!j && (j.status === 'succeeded' || j.status === 'failed' || j.status === 'cancelled');
