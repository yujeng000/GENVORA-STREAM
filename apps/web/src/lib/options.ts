import type { EffectiveOptions, ProcessingOptions, VideoOverrides } from '../types';

export const DEFAULT_OPTIONS: ProcessingOptions = {
  translation_enabled: true,
  dubbing_enabled: false,
  subtitle_mode: 'both',
  target_language: 'id',
  source_language: 'auto',
};

/**
 * Aturan yang sama dengan backend (core/src/options.rs):
 * dubbing butuh terjemahan; subtitle terjemahan hanya ada bila terjemahan aktif.
 * Preferensi pengguna tidak diubah, hanya nilai efektifnya.
 */
export function effectiveOptions(o: ProcessingOptions): EffectiveOptions {
  const e = { ...o };
  if (!e.translation_enabled) {
    e.dubbing_enabled = false;
    if (e.subtitle_mode === 'translated' || e.subtitle_mode === 'both') e.subtitle_mode = 'original';
  }
  const wantsTranslatedSubs = e.subtitle_mode === 'translated' || e.subtitle_mode === 'both';
  const playback_mode = e.dubbing_enabled ? 'dubbed' : e.translation_enabled && wantsTranslatedSubs ? 'subtitled' : 'original';
  return { ...e, playback_mode };
}

export const LANGUAGES: { code: string; label: string }[] = [
  { code: 'id', label: 'Indonesia' },
  { code: 'en', label: 'Inggris' },
  { code: 'ms', label: 'Melayu' },
  { code: 'ja', label: 'Jepang' },
  { code: 'ko', label: 'Korea' },
  { code: 'zh', label: 'Mandarin' },
  { code: 'es', label: 'Spanyol' },
  { code: 'fr', label: 'Prancis' },
  { code: 'de', label: 'Jerman' },
  { code: 'ar', label: 'Arab' },
];

export function languageLabel(code: string): string {
  return LANGUAGES.find((l) => l.code === code)?.label ?? code.toUpperCase();
}

export const SUBTITLE_MODES: { value: ProcessingOptions['subtitle_mode']; label: string }[] = [
  { value: 'both', label: 'Asli + terjemahan' },
  { value: 'translated', label: 'Terjemahan saja' },
  { value: 'original', label: 'Asli saja' },
  { value: 'off', label: 'Tanpa subtitle' },
];

/** Pilihan bahasa sumber: deteksi otomatis (mengikuti bahasa transkrip) + semua bahasa. */
export const SOURCE_LANGUAGES: { code: string; label: string }[] = [{ code: 'auto', label: 'Otomatis (ikuti transkrip)' }, ...LANGUAGES];

export const sourceLabel = (code: string): string => (code === 'auto' ? 'Otomatis' : languageLabel(code));

/** Cermin `ProcessingOptions::with_overrides` di backend: hanya field yang diisi yang menimpa global. */
export function applyOverrides(global: ProcessingOptions, ov: VideoOverrides | null | undefined): ProcessingOptions {
  const o = { ...global };
  if (!ov) return o;
  if (ov.translation_enabled != null) o.translation_enabled = ov.translation_enabled;
  if (ov.dubbing_enabled != null) o.dubbing_enabled = ov.dubbing_enabled;
  if (ov.source_language != null) o.source_language = ov.source_language;
  if (ov.target_language != null) o.target_language = ov.target_language;
  if (ov.subtitle_mode != null) o.subtitle_mode = ov.subtitle_mode;
  return o;
}

export const EMPTY_OVERRIDES: VideoOverrides = { translation_enabled: null, dubbing_enabled: null, source_language: null, target_language: null, subtitle_mode: null };

/** Ubah satu field override; `null` = ikuti global. Mengembalikan objek baru (input tidak diubah). */
export function setOverride<K extends keyof VideoOverrides>(current: VideoOverrides | null | undefined, key: K, value: VideoOverrides[K]): VideoOverrides {
  return { ...EMPTY_OVERRIDES, ...(current ?? {}), [key]: value };
}

export const hasOverrides = (ov: VideoOverrides | null | undefined): boolean => !!ov && Object.values(ov).some((v) => v != null);
