import { describe, expect, it } from 'vitest';
import { applyOverrides, DEFAULT_OPTIONS, effectiveOptions, hasOverrides, setOverride } from './options';
import { planSubtitle, translateAvailability, translationFor } from './translation';
import { KIND_LABEL, progressLabel } from './jobs';
import type { Job, MediaRecord, TranslationInfo, TranslationStatus } from '../types';

const info = (o: Partial<TranslationInfo> = {}): TranslationInfo => ({ source_language: 'en', target_language: 'id', provider: 'mock', segment_count: 3, translated_count: 3, failed_count: 0, updated_at: 7, ...o });
const rec = (o: Partial<MediaRecord> = {}): MediaRecord =>
  ({ id: 'm1', transcript: { language: 'en', segment_count: 3, duration: 5, model: 't', created_at: 1 }, translations: [], overrides: null, ...o }) as MediaRecord;
const eff = (o = {}) => effectiveOptions({ ...DEFAULT_OPTIONS, ...o });
const provider = (o: Partial<TranslationStatus> = {}): TranslationStatus => ({ configured: true, available: true, provider: null, reason: null, ...o });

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
    expect(ok({ provider: provider({ available: false }) }).canStart).toBe(false);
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
