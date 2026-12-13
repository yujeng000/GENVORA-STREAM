import type { Dubbing, DubbingInfo, EffectiveOptions, Job, MediaRecord, TtsStatus } from '../types';
import { isActiveJob, isPlayable } from '../types';
import { languageLabel } from './options';
import type { Availability } from './translation';
import { api } from '../services/api';

/** Pilihan audio pemutar. Subtitle tidak ikut berubah: ia selalu mengikuti pengaturan pengguna. */
export type AudioChoice = 'original' | 'dubbed';

/**
 * Ringkasan dubbing di metadata untuk bahasa tujuan. Ringkasan ini TIDAK divalidasi ulang
 * backend saat dibaca (bisa basi setelah terjemahan berubah), jadi hanya dipakai untuk tahu
 * bahwa ada sesuatu yang perlu dikonfirmasi lewat GET /dubbing — bukan untuk menawarkan trek.
 */
export function dubbingInfoFor(rec: MediaRecord, target: string): DubbingInfo | null {
  return rec.dubbings?.find((x) => x.target_language === target) ?? null;
}

export interface DubbingCounts {
  total: number;
  ok: number;
  failed: number;
  unsyncable: number;
  skipped: number;
  pending: number;
}

/** Hitungan segmen dari manifest yang sudah dikonfirmasi (sumber kebenaran, bukan ringkasan metadata). */
export function dubbingCounts(d: Dubbing): DubbingCounts {
  const c: DubbingCounts = { total: d.segments.length, ok: 0, failed: 0, unsyncable: 0, skipped: 0, pending: 0 };
  for (const s of d.segments) c[s.status] += 1;
  return c;
}

/** Hasil akhir: tidak ada yang gagal/belum. `unsyncable`/`skipped` adalah hasil akhir, bukan kegagalan. */
export const dubbingFinished = (d: Dubbing): boolean => {
  const c = dubbingCounts(d);
  return c.failed === 0 && c.pending === 0;
};

/** Cermin `TtsEngine::check_language`: daftar kosong = tidak dibatasi, varian regional mengikuti bahasa dasar. */
export function ttsSupportsLanguage(tts: TtsStatus | null, language: string): boolean {
  const langs = tts?.provider?.languages ?? [];
  if (langs.length === 0) return true;
  const primary = language.split('-')[0] ?? language;
  return langs.some((x) => x === language || x === primary);
}

/**
 * Kapan tombol "Buat dubbing" boleh aktif. Urutannya mengikuti backend (saklar dulu, lalu bahan,
 * lalu provider) dan backend tetap memvalidasi ulang — termasuk terjemahan basi, yang ringkasan
 * metadata di sini tidak dapat membuktikannya.
 * `dubbing` adalah manifest yang SUDAH dikonfirmasi GET /dubbing (null bila belum ada/basi).
 * `voice` adalah suara yang benar-benar akan diminta (pilihan pengguna atau bawaan backend).
 */
export function dubAvailability(args: {
  rec: MediaRecord;
  eff: Pick<EffectiveOptions, 'translation_enabled' | 'dubbing_enabled' | 'target_language'>;
  tts: TtsStatus | null;
  job: Job | undefined;
  dubbing: Dubbing | null;
  voice?: string | null;
}): Availability {
  const { rec, eff, tts, job, dubbing } = args;
  const target = eff.target_language;
  if (!eff.translation_enabled) return { canStart: false, reason: 'Terjemahan dimatikan untuk video ini, jadi dubbing tidak dijalankan.' };
  if (!eff.dubbing_enabled) return { canStart: false, reason: 'Dubbing dimatikan untuk video ini. Nyalakan saklar dubbing di atas untuk membuatnya.' };
  if (!rec.transcript) return { canStart: false, reason: 'Buat transkrip dan terjemahan dulu; dubbing memakai hasil terjemahan sebagai bahan.' };
  const tr = rec.translations.find((x) => x.target_language === target);
  if (!tr) return { canStart: false, reason: `Buat terjemahan ke ${languageLabel(target)} dulu; dubbing memakai hasil terjemahan sebagai bahan.` };
  if (tr.translated_count === 0) return { canStart: false, reason: 'Tidak ada segmen terjemahan yang valid untuk didubbing.' };
  if (!tts) return { canStart: false, reason: 'Memeriksa provider TTS…' };
  if (!tts.configured) return { canStart: false, reason: tts.reason ?? 'Provider TTS belum dikonfigurasi.' };
  if (!tts.available) return { canStart: false, reason: tts.reason ?? 'Provider TTS tidak dapat dijangkau.' };
  if (!ttsSupportsLanguage(tts, target)) return { canStart: false, reason: `Provider TTS tidak mendukung bahasa ${languageLabel(target)}.` };
  if (job && isActiveJob(job)) return { canStart: false, reason: null };
  // Persis aturan 409 backend: hasil selesai untuk provider+suara yang sama tidak dibuat ulang
  // (kecuali treknya hilang padahal ada segmen yang berhasil). Suara lain tetap boleh dibuat.
  if (dubbing && tts.provider && dubbing.provider === tts.provider.id && dubbing.voice === (args.voice ?? null) && dubbingFinished(dubbing)) {
    const c = dubbingCounts(dubbing);
    if (c.ok === 0 || dubbing.track_file) return { canStart: false, reason: 'Dubbing ke bahasa ini sudah ada. Hapus dulu untuk membuat ulang.' };
  }
  return { canStart: true, reason: null };
}

export interface AudioPlan {
  /** Audio yang benar-benar diputar (pilihan pengguna setelah divalidasi). */
  choice: AudioChoice;
  /** URL trek dubbing bila `choice` dubbed, selain itu null (pemutar berperilaku seperti semula). */
  src: string | null;
  /** Trek dubbing boleh ditawarkan sekarang. */
  canDub: boolean;
  /** Penjelasan singkat bila yang diputar berbeda dari yang dipilih. */
  note: string | null;
}

/**
 * Memvalidasi pilihan audio terhadap keadaan saat ini. Trek hanya ditawarkan dari manifest yang
 * sudah dikonfirmasi GET /dubbing untuk video dan bahasa ini, yang memang punya trek dan segmen
 * berhasil, dan selama dubbing aktif. Selain itu jatuh ke audio asli dengan alasan — audio asli
 * tidak pernah hilang dan file asli tidak diubah.
 */
export function planAudio(args: {
  rec: MediaRecord;
  eff: Pick<EffectiveOptions, 'dubbing_enabled' | 'target_language'>;
  dubbing: Dubbing | null;
  choice: AudioChoice;
}): AudioPlan {
  const { rec, eff, dubbing, choice } = args;
  const target = eff.target_language;
  const confirmed = dubbing && dubbing.video_id === rec.id && dubbing.target_language === target ? dubbing : null;
  const hasTrack = !!confirmed?.track_file && dubbingCounts(confirmed).ok > 0;
  const canDub = eff.dubbing_enabled && hasTrack && isPlayable(rec);
  if (choice === 'original') return { choice, src: null, canDub, note: null };
  if (canDub && confirmed) return { choice, src: api.dubbingAudioUrl(rec.id, target, confirmed.updated_at), canDub, note: null };
  const why = !eff.dubbing_enabled
    ? 'dubbing dimatikan untuk video ini'
    : !isPlayable(rec)
      ? 'video ini belum bisa diputar di browser'
    : !confirmed
      ? `dubbing ke ${languageLabel(target)} belum tersedia`
      : 'tidak ada segmen dubbing yang masuk trek (semua gagal atau tidak muat di slotnya)';
  return { choice: 'original', src: null, canDub, note: `Audio dubbing tidak diputar karena ${why}. Memutar audio asli.` };
}

/** Ringkasan satu baris hasil dubbing untuk UI (dari manifest terkonfirmasi). */
export function dubbingSummary(d: Dubbing): string {
  const c = dubbingCounts(d);
  const base = `${c.ok} dari ${c.total} segmen didubbing ke ${languageLabel(d.target_language)} (${d.provider}${d.voice ? `, suara ${d.voice}` : ''})`;
  const extra = [
    c.unsyncable > 0 ? `${c.unsyncable} tidak muat di slotnya` : null,
    c.failed > 0 ? `${c.failed} gagal` : null,
    c.skipped > 0 ? `${c.skipped} tanpa terjemahan` : null,
    c.pending > 0 ? `${c.pending} belum selesai` : null,
  ].filter((x): x is string => x !== null);
  return extra.length > 0 ? `${base}, ${extra.join(', ')}` : base;
}

/**
 * Selisih video/audio yang masih dibiarkan. Di bawah ini koreksi justru terdengar sebagai
 * lompatan kecil; `timeupdate` hanya datang beberapa kali per detik, jadi ambang yang jauh
 * lebih kecil tidak akan pernah tercapai dengan mulus.
 */
export const DRIFT_TOLERANCE_SECS = 0.25;

/**
 * Waktu yang harus dituju elemen audio agar sejajar video, atau null bila sudah cukup sejajar.
 * Video adalah acuan: audio yang digeser, tidak pernah sebaliknya.
 */
export function driftCorrection(videoTime: number, audioTime: number, tolerance: number = DRIFT_TOLERANCE_SECS): number | null {
  if (!Number.isFinite(videoTime) || !Number.isFinite(audioTime)) return null;
  return Math.abs(videoTime - audioTime) > tolerance ? videoTime : null;
}
