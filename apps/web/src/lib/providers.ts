import type { ProviderAttempt, ProviderKind, ProviderRef, TranslationProviderInfo, TtsProviderInfo } from '../types';

/**
 * Logika rantai provider (v0.6), cermin aturan backend di core/src/providers.rs,
 * core/src/translation/mod.rs, dan core/src/tts/mod.rs. Backend tetap yang
 * memvalidasi ulang saat job dibuat; di sini hanya agar tombol dan penjelasan
 * UI tidak mengasumsikan satu provider lagi.
 */

/** Bentuk bersama satu mata rantai, apa pun info providernya. */
export interface ChainNode<P extends { id: string; name: string; kind: ProviderKind }> {
  priority: number;
  role: 'primary' | 'fallback';
  available: boolean;
  reason: string | null;
  checked_at: number;
  timeout_secs: number;
  provider: P;
}

/** Rantai dalam urutan prioritas (salinan; input tidak diubah). */
export const sortedChain = <P extends { id: string; name: string; kind: ProviderKind }>(nodes: ChainNode<P>[]): ChainNode<P>[] =>
  nodes.slice().sort((a, b) => a.priority - b.priority);

/**
 * Cermin pemeriksaan bahasa backend: daftar kosong berarti aplikasi tidak
 * membatasinya (BUKAN jaminan mesinnya bisa semua bahasa), dan varian
 * regional mengikuti bahasa dasarnya (pt-br cukup punya pt).
 */
export function languageSupported(languages: string[], language: string): boolean {
  if (languages.length === 0) return true;
  const primary = language.split('-')[0] ?? language;
  return languages.some((x) => x === language || x === primary);
}

/** Satu provider terjemahan layak untuk pasangan bahasa ini (termasuk deteksi otomatis). */
export function translationEligible(info: TranslationProviderInfo, source: string, target: string): boolean {
  if (source === 'auto' && !info.supports_auto_detect) return false;
  return (source === 'auto' || languageSupported(info.languages, source)) && languageSupported(info.languages, target);
}

/** Daftar suara kosong = tidak dibatasi aplikasi; tanpa pilihan suara selalu layak. */
export const voiceSupported = (info: TtsProviderInfo, voice: string | null): boolean =>
  voice === null || info.voices.length === 0 || info.voices.includes(voice);

/** Bahasa dan suara harus dapat dilayani provider yang SAMA, seperti backend. */
export const ttsEligible = (info: TtsProviderInfo, language: string, voice: string | null): boolean =>
  languageSupported(info.languages, language) && voiceSupported(info, voice);

export interface ChainAssessment<P extends { id: string; name: string; kind: ProviderKind }> {
  /** Provider yang layak untuk pilihan ini, dalam urutan prioritas (sehat atau tidak). */
  eligible: ChainNode<P>[];
  /** Provider layak pertama yang sehat pada pemeriksaan terakhir, atau null. */
  usable: ChainNode<P> | null;
  /**
   * Penjelasan bila yang sehat bukan provider utama. Backend tetap mencoba
   * menurut urutan rantai saat job berjalan (health bisa berubah), jadi ini
   * tidak menjanjikan provider mana yang akhirnya mengerjakan.
   */
  note: string | null;
}

/** Menilai rantai untuk satu pilihan (bahasa/suara) tanpa mengasumsikan provider utama hidup. */
export function assessChain<P extends { id: string; name: string; kind: ProviderKind }>(
  nodes: ChainNode<P>[],
  eligible: (info: P) => boolean,
): ChainAssessment<P> {
  const chain = sortedChain(nodes);
  const fit = chain.filter((n) => eligible(n.provider));
  const usable = fit.find((n) => n.available) ?? null;
  const primary = chain[0];
  let note: string | null = null;
  if (usable && primary && usable.provider.id !== primary.provider.id) {
    const why = !primary.available
      ? `Provider utama ${primary.provider.name} tidak dapat dijangkau pada pemeriksaan terakhir`
      : `Provider utama ${primary.provider.name} tidak mendukung pilihan ini`;
    note = `${why}; cadangan ${usable.provider.name} sehat, jadi pekerjaan tetap bisa dimulai.`;
  }
  return { eligible: fit, usable, note };
}

/** Alasan semua provider yang layak sedang mati: alasan provider layak pertama, bila backend memberinya. */
export function chainDownReason<P extends { id: string; name: string; kind: ProviderKind }>(eligible: ChainNode<P>[], fallback: string): string {
  const reasons = eligible.map((n) => n.reason).filter((r): r is string => !!r);
  if (eligible.length > 1) return `Semua provider yang mendukung pilihan ini tidak dapat dijangkau${reasons[0] ? ` (${reasons[0]})` : ''}.`;
  return reasons[0] ?? fallback;
}

/** Mock tidak pernah dicampur provider nyata oleh backend, jadi satu mock berarti seluruh rantai tiruan. */
export const isMockChain = <P extends { id: string; name: string; kind: ProviderKind }>(nodes: ChainNode<P>[]): boolean =>
  nodes.some((n) => n.provider.kind === 'mock');

export const hasRemote = <P extends { id: string; name: string; kind: ProviderKind }>(nodes: ChainNode<P>[]): boolean =>
  nodes.some((n) => n.provider.kind === 'remote');

/** Cermin `ProviderRef::is_mock`: provenans lama tanpa kind tetap mock dari id-nya. */
export const isMockRef = (r: ProviderRef): boolean => r.kind === 'mock' || r.id === 'mock';

/** Cermin `providers::same_mockness`: hasil lama dan rantai sekarang sama-sama mock atau sama-sama nyata. */
export const sameMockness = (old: ProviderRef[], current: ProviderRef[]): boolean =>
  old.some(isMockRef) === current.some(isMockRef);

export const chainRefs = <P extends { id: string; name: string; kind: ProviderKind }>(nodes: ChainNode<P>[]): ProviderRef[] =>
  sortedChain(nodes).map((n) => ({ id: n.provider.id, name: n.provider.name, kind: n.provider.kind }));

/** Kepala berkas hasil: skema 2 apa adanya; hasil lama tanpa daftar hanya dikenal id utamanya. */
export function effectiveRefs(providers: ProviderRef[] | undefined, provider: string, kind?: ProviderKind): ProviderRef[] {
  if (providers && providers.length > 0) return providers;
  return [{ id: provider, name: provider, kind: kind ?? (provider === 'mock' ? 'mock' : null) }];
}

export interface Provenance {
  id: string;
  name: string;
  kind: ProviderRef['kind'];
  count: number;
}

/**
 * Penghasil segmen yang sebenarnya, dari provider tiap segmen — bukan dari
 * kepala berkas, yang juga memuat provider terkonfigurasi yang mungkin tidak
 * mengerjakan apa pun. Urutannya mengikuti kepala berkas; id asing (tidak
 * seharusnya ada pada berkas sah) tetap ditampilkan di belakang, tidak dibuang.
 */
export function segmentProvenance(producerIds: (string | null)[], refs: ProviderRef[]): Provenance[] {
  const counts = new Map<string, number>();
  for (const id of producerIds) if (id) counts.set(id, (counts.get(id) ?? 0) + 1);
  const known = refs.filter((r) => counts.has(r.id)).map((r) => ({ id: r.id, name: r.name, kind: r.kind, count: counts.get(r.id) ?? 0 }));
  const rest = [...counts.entries()]
    .filter(([id]) => !refs.some((r) => r.id === id))
    .map(([id, count]) => ({ id, name: id, kind: null, count }));
  return [...known, ...rest];
}

/** Satu kalimat campuran provider, atau null bila hasilnya tidak campuran. */
export function mixedProvenanceNote(provenance: Provenance[]): string | null {
  if (provenance.length < 2) return null;
  return `Campuran provider: ${provenance.map((p) => `${p.name} ${p.count} segmen`).join(', ')}.`;
}

export const KIND_LABEL_PROVIDER: Record<ProviderKind, string> = {
  mock: 'Tiruan',
  local: 'Lokal (loopback)',
  remote: 'Host lain',
};

export const CAPABILITY_LABEL: Record<ProviderAttempt['capability'], string> = {
  translation: 'Terjemahan',
  tts: 'TTS',
};

export const ERROR_CLASS_LABEL: Record<NonNullable<ProviderAttempt['error_class']>, string> = {
  unavailable: 'tidak tersedia',
  rejected: 'ditolak',
  invalid: 'hasil tidak valid',
  timeout: 'melewati batas waktu',
};

/** Durasi satu percobaan: milidetik untuk yang singkat, detik untuk yang lama. */
export function formatAttemptDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return '—';
  return ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1).replace('.', ',')} dtk`;
}

/** Daftar bahasa apa adanya; kosong dijelaskan jujur, bukan "semua bahasa". */
export const languagesLabel = (languages: string[]): string =>
  languages.length === 0 ? 'Tidak dibatasi aplikasi (kemampuan mesinnya sendiri, bukan jaminan semua bahasa)' : languages.join(', ');

/** Daftar suara apa adanya; kosong = aplikasi tidak membatasinya. */
export const voicesLabel = (voices: string[]): string => (voices.length === 0 ? 'Tidak dibatasi aplikasi' : voices.join(', '));

/**
 * Suara yang benar-benar bisa ditawarkan sebagai pilihan. Hanya bila SEMUA
 * provider membatasi suaranya daftar gabungannya lengkap; bila ada yang tidak
 * dibatasi, dropdown akan tampak lengkap padahal tidak, jadi tidak ditawarkan
 * (suara bawaan backend tetap dipakai).
 */
export function selectableVoices(nodes: ChainNode<TtsProviderInfo>[]): string[] {
  if (nodes.length === 0 || nodes.some((n) => n.provider.voices.length === 0)) return [];
  return [...new Set(sortedChain(nodes).flatMap((n) => n.provider.voices))];
}
