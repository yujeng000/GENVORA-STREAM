import { describe, expect, it } from 'vitest';
import { applyOverrides, DEFAULT_OPTIONS, effectiveOptions, hasOverrides, setOverride } from './options';
import { planSubtitle, translateAvailability, translationFor, translationProvenance, translationSummary } from './translation';
import { KIND_LABEL, progressLabel } from './jobs';
import type { Job, MediaRecord, Translation, TranslationInfo, TranslationProviderInfo, TranslationProviderStatus, TranslationStatus } from '../types';

const info = (o: Partial<TranslationInfo> = {}): TranslationInfo => ({ source_language: 'en', target_language: 'id', provider: 'mock', providers: [], segment_count: 3, translated_count: 3, failed_count: 0, updated_at: 7, ...o });
const rec = (o: Partial<MediaRecord> = {}): MediaRecord =>
  ({ id: 'm1', transcript: { language: 'en', segment_count: 3, duration: 5, model: 't', created_at: 1 }, translations: [], overrides: null, ...o }) as MediaRecord;
const eff = (o = {}) => effectiveOptions({ ...DEFAULT_OPTIONS, ...o });
const trInfo = (o: Partial<TranslationProviderInfo> = {}): TranslationProviderInfo => ({ id: 'hymt3', name: 'Hy-MT3', kind: 'local', supports_auto_detect: true, max_batch_items: 8, max_batch_chars: 4000, languages: [], ...o });
const node = (priority: number, info: TranslationProviderInfo = trInfo(), available = true, reason: string | null = null): TranslationProviderStatus => ({
  priority, role: priority === 1 ? 'primary' : 'fallback', available, reason, checked_at: 100, timeout_secs: 120, provider: info,
});
const provider = (o: Partial<TranslationStatus> = {}): TranslationStatus => ({ configured: true, available: true, provider: trInfo(), providers: [node(1)], retries: 1, reason: null, ...o });
const nllb = trInfo({ id: 'nllb', name: 'NLLB' });

describe('override per video (cermin backend)', () => {
  it('hanya field yang diisi menimpa; global tidak berubah', () => {
    const g = { ...DEFAULT_OPTIONS };
    const b = applyOverrides(g, setOverride(null, 'target_language', 'en'));
    expect([b.target_language, b.translation_enabled, b.source_language]).toEqual(['en', true, 'auto']);
    expect(g.target_language).toBe('id');
    expect(applyOverrides(g, null)).toEqual(g);
  });
  it('video C: translation OFF -> subtitle terjemahan tidak efektif', () => {
    const c = effectiveOptions(applyOverrides(DEFAULT_OPTIONS, setOverride(null, 'translation_enabled', false)));
    expect([c.translation_enabled, c.subtitle_mode]).toEqual([false, 'original']);
  });
  it('setOverride tidak mengubah input dan mendeteksi override', () => {
    const a = setOverride(null, 'subtitle_mode', 'off');
    const b = setOverride(a, 'target_language', 'ja');
    expect(a.target_language).toBeNull();
    expect(hasOverrides(b) && !hasOverrides(null)).toBe(true);
  });
});

describe('pemilihan subtitle', () => {
  const withTr = rec({ translations: [info()] });
  it('empat mode', () => {
    expect(planSubtitle(withTr, eff({ subtitle_mode: 'off' })).track).toBeNull();
    expect(planSubtitle(withTr, eff({ subtitle_mode: 'original' })).track?.src).toBe('/api/media/m1/transcript.vtt');
    expect(planSubtitle(withTr, eff({ subtitle_mode: 'translated' })).track?.src).toBe('/api/media/m1/subtitle.vtt?mode=translated&lang=id&v=7');
    expect(planSubtitle(withTr, eff({ subtitle_mode: 'both' })).track?.src).toBe('/api/media/m1/subtitle.vtt?mode=both&lang=id&v=7');
  });
  it('terjemahan hanya muncul jika hasil tersedia', () => {
    expect(planSubtitle(rec(), eff({ subtitle_mode: 'translated' })).track).toBeNull();
    const both = planSubtitle(rec(), eff({ subtitle_mode: 'both' }));
    expect(both.track?.src).toBe('/api/media/m1/transcript.vtt');
    expect(both.note).toContain('belum tersedia');
    expect(translationFor(rec({ translations: [info({ translated_count: 0 })] }), 'id')).toBeNull();
  });
  it('subtitle asli tetap ada saat translation OFF; tanpa transkrip tidak ada', () => {
    expect(planSubtitle(withTr, eff({ translation_enabled: false, subtitle_mode: 'both' })).track?.src).toBe('/api/media/m1/transcript.vtt');
    expect(planSubtitle(rec({ transcript: null }), eff()).track).toBeNull();
  });
});

describe('ketersediaan tombol terjemah', () => {
  const job = (status: Job['status']) => ({ status }) as Job;
  const ok = (o: object = {}) => translateAvailability({ rec: rec(), eff: eff(), provider: provider(), job: undefined, ...o });
  it('aktif bila semua syarat terpenuhi', () => expect(ok().canStart).toBe(true));
  it('OFF, tanpa transkrip, provider, bahasa sama, job aktif', () => {
    expect(ok({ eff: eff({ translation_enabled: false }) }).reason).toContain('dimatikan');
    expect(ok({ rec: rec({ transcript: null }) }).reason).toContain('transkrip');
    expect(ok({ provider: provider({ configured: false, reason: 'belum dikonfigurasi' }) }).canStart).toBe(false);
    expect(ok({ provider: provider({ available: false, providers: [node(1, trInfo(), false, 'koneksi ditolak')] }) }).reason).toBe('koneksi ditolak');
    expect(ok({ eff: eff({ target_language: 'en' }) }).reason).toContain('sama');
    expect(ok({ job: job('running') }).canStart).toBe(false);
    expect(ok({ job: job('failed') }).canStart).toBe(true);
  });
});

describe('label job terjemahan', () => {
  it('label', () => {
    expect(KIND_LABEL.translate).toBe('Terjemahan');
    expect(progressLabel({ kind: 'translate', status: 'running', progress: 0.5 } as Job)).toBe('Menerjemahkan 50%');
  });
});

describe('rantai provider terjemahan (v0.6)', () => {
  const ok = (o: object = {}) => translateAvailability({ rec: rec(), eff: eff(), provider: provider(), job: undefined, ...o });
  it('utama mati, cadangan sehat: tetap bisa dimulai dan dikatakan', () => {
    const a = ok({ provider: provider({ providers: [node(1, trInfo(), false, 'koneksi ditolak'), node(2, nllb)] }) });
    expect(a.canStart).toBe(true);
    expect(a.note).toContain('Provider utama Hy-MT3 tidak dapat dijangkau');
    expect(a.note).toContain('cadangan NLLB sehat');
  });
  it('semua yang layak mati memblokir, walau ada provider sehat yang tidak mendukung bahasanya', () => {
    const a = ok({ provider: provider({ providers: [node(1, trInfo(), false, 'mati'), node(2, trInfo({ id: 'nllb', name: 'NLLB', languages: ['ja'] }))] }) });
    expect([a.canStart, a.reason]).toEqual([false, 'mati']);
    const all = ok({ provider: provider({ available: false, providers: [node(1, trInfo(), false, 'mati'), node(2, nllb, false, 'mati juga')] }) });
    expect(all.reason).toContain('Semua provider yang mendukung pilihan ini tidak dapat dijangkau');
  });
  it('utama sehat tetapi tidak mendukung bahasanya, cadangan mendukung', () => {
    const a = ok({ provider: provider({ providers: [node(1, trInfo({ languages: ['ja', 'ko'] })), node(2, nllb)] }) });
    expect(a.canStart).toBe(true);
    expect(a.note).toContain('tidak mendukung pilihan ini');
    expect(ok({ provider: provider({ providers: [node(1, trInfo({ languages: ['ja'] }))] }) }).reason).toContain('tidak mendukung Inggris ke Indonesia');
  });
  it('bahasa transkrip tidak dikenal jatuh ke deteksi otomatis seperti backend', () => {
    const r = rec({ transcript: { language: 'undetermined', segment_count: 3, duration: 5, model: 't', created_at: 1 } });
    expect(ok({ rec: r, provider: provider({ providers: [node(1, trInfo({ supports_auto_detect: false }))] }) }).reason).toContain('deteksi bahasa otomatis');
    expect(ok({ rec: r }).canStart).toBe(true);
  });
  it('provenans dari segmen, bukan kepala berkas: cadangan yang tidak mengerjakan tidak disebut', () => {
    const seg = (id: number, who: string, status: 'ok' | 'failed' = 'ok') => ({
      id, video_id: 'm1', start: id, end: id + 1, text: 'a', translation: status === 'ok' ? 'b' : null, status,
      error: status === 'ok' ? null : 'gagal', source_language: 'en', target_language: 'id', provider: who,
    });
    const manifest: Translation = {
      schema_version: 2, video_id: 'm1', source_language: 'en', target_language: 'id', provider: 'hymt3',
      providers: [{ id: 'hymt3', name: 'Hy-MT3', kind: 'local' }, { id: 'nllb', name: 'NLLB', kind: 'local' }, { id: 'ollama', name: 'Ollama', kind: 'local' }],
      transcript_fingerprint: 'f', created_at: 1, updated_at: 2,
      segments: [seg(0, 'hymt3'), seg(1, 'hymt3'), seg(2, 'nllb'), seg(3, 'ollama', 'failed')],
    };
    expect(translationProvenance(manifest).map((x) => [x.id, x.count])).toEqual([['hymt3', 2], ['nllb', 1]]);
    expect(translationSummary(info({ provider: 'hymt3', segment_count: 4, translated_count: 3, failed_count: 1 }), manifest)).toContain('(hymt3 + nllb)');
    expect(translationSummary(info())).toContain('(mock)'); // tanpa manifest: hanya id utama yang dikenal
  });
});
