import type { EffectiveOptions, ProcessingOptions } from '../types';

export const DEFAULT_OPTIONS: ProcessingOptions = {
  translation_enabled: true,
  dubbing_enabled: false,
  subtitle_mode: 'both',
  target_language: 'id',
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
