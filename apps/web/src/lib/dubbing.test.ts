import { describe, expect, it } from 'vitest';
import { driftCorrection, dubAvailability, dubbingCounts, dubbingInfoFor, dubbingProvenance, dubbingSummary, planAudio, ttsSupportsLanguage } from './dubbing';
import { applyOverrides, DEFAULT_OPTIONS, effectiveOptions, setOverride } from './options';
import type { DubbedSegmentStatus, Dubbing, DubbingInfo, Job, MediaRecord, TtsProviderInfo, TtsProviderStatus, TtsStatus } from '../types';

const seg = (id: number, status: DubbedSegmentStatus) => ({
  id, video_id: 'm1', start: id * 3, end: id * 3 + 3, slot_start: id * 3, slot_end: id * 3 + 3, text: `Asli ${id}`,
  translation: status === 'skipped' ? null : `[id] Asli ${id}`, status, error: status === 'ok' ? null : 'alasan segmen',
  audio_file: status === 'ok' ? `seg-${id}.wav` : null, audio_duration_secs: status === 'ok' ? 1 : null, tempo: status === 'ok' ? 1 : null, provider: null,
});
const dubbing = (statuses: DubbedSegmentStatus[] = ['ok', 'ok', 'ok'], o: Partial<Dubbing> = {}): Dubbing => ({
  schema_version: 1, video_id: 'm1', source_language: 'en', target_language: 'id', provider: 'mock', providers: [], provider_kind: 'mock',
  voice: null, fingerprint: 'f', created_at: 1, updated_at: 9, track_file: statuses.includes('ok') ? 'dubbing.id.m4a' : null,
  track_duration_secs: 9, segments: statuses.map((s, i) => seg(i, s)), ...o,
});
const info = (o: Partial<DubbingInfo> = {}): DubbingInfo => ({
  target_language: 'id', provider: 'mock', providers: [], provider_kind: 'mock', voice: null, segment_count: 3, dubbed_count: 3,
  failed_count: 0, unsyncable_count: 0, skipped_count: 0, pending_count: 0, has_track: true, track_duration_secs: 9, updated_at: 9, ...o,
});
const rec = (o: Partial<MediaRecord> = {}): MediaRecord =>
  ({
    id: 'm1', browser_playable: true, playback_file: null, transcript: { language: 'en', segment_count: 3, duration: 9, model: 't', created_at: 1 },
    translations: [{ source_language: 'en', target_language: 'id', provider: 'mock', providers: [], segment_count: 3, translated_count: 3, failed_count: 0, updated_at: 7 }],
    dubbings: [], overrides: null, ...o,
  }) as MediaRecord;
const eff = (o = {}) => effectiveOptions({ ...DEFAULT_OPTIONS, dubbing_enabled: true, ...o });
const ttsInfo = (o: Partial<TtsProviderInfo> = {}): TtsProviderInfo => ({ id: 'mock', name: 'Mock', kind: 'mock', languages: [], voices: ['mock-tone'], ...o });
const node = (priority: number, info: TtsProviderInfo = ttsInfo(), available = true, reason: string | null = null): TtsProviderStatus => ({
  priority, role: priority === 1 ? 'primary' : 'fallback', available, reason, checked_at: 100, timeout_secs: 60, provider: info,
});
const tts = (o: Partial<TtsStatus> = {}): TtsStatus => ({
  configured: true, available: true, default_voice: null, retries: 1, reason: null,
  provider: ttsInfo(), providers: [node(1)], ...o,
});
const local = ttsInfo({ id: 'local', name: 'Worker lokal', kind: 'local', voices: [] });
const local2 = ttsInfo({ id: 'local2', name: 'Worker lokal kedua', kind: 'local', voices: [] });

describe('ketersediaan tombol dubbing', () => {
  const ok = (o: object = {}) => dubAvailability({ rec: rec(), eff: eff(), tts: tts(), job: undefined, dubbing: null, ...o });
  it('aktif bila semua syarat terpenuhi', () => expect(ok()).toEqual({ canStart: true, reason: null, note: null }));
  it('saklar, bahan, provider, bahasa, dan job aktif memberi alasan Indonesia', () => {
    expect(ok({ eff: eff({ translation_enabled: false }) }).reason).toContain('Terjemahan dimatikan');
    expect(ok({ eff: eff({ dubbing_enabled: false }) }).reason).toContain('Dubbing dimatikan');
    expect(ok({ rec: rec({ transcript: null }) }).reason).toContain('transkrip');
    expect(ok({ rec: rec({ translations: [] }) }).reason).toContain('terjemahan ke Indonesia');
    expect(ok({ rec: rec({ translations: [{ ...rec().translations[0], translated_count: 0 }] }) }).reason).toContain('Tidak ada segmen terjemahan');
    expect(ok({ tts: null }).reason).toContain('Memeriksa provider TTS');
    expect(ok({ tts: tts({ configured: false, provider: null, providers: [], reason: 'Provider TTS belum dikonfigurasi (GENVORA_TTS_PROVIDER).' }) }).reason).toContain('belum dikonfigurasi');
    expect(ok({ tts: tts({ available: false, providers: [node(1, ttsInfo(), false, 'Provider TTS tidak tersedia: koneksi ditolak')] }) }).canStart).toBe(false);
    expect(ok({ tts: tts({ providers: [node(1, { ...local, languages: ['en'] })] }) }).reason).toContain('tidak mendukung bahasa Indonesia');
    expect(ok({ job: { status: 'running' } as Job })).toEqual({ canStart: false, reason: null });
    expect(ok({ job: { status: 'failed' } as Job }).canStart).toBe(true);
  });
  it('hasil selesai provider+suara yang sama tidak dibuat ulang; suara lain dan trek hilang boleh', () => {
    expect(ok({ dubbing: dubbing() }).reason).toContain('sudah ada');
    expect(ok({ dubbing: dubbing(), voice: 'mock-tone' }).canStart).toBe(true);
    expect(ok({ dubbing: dubbing(['ok', 'ok'], { track_file: null }) }).canStart).toBe(true);
    // Semua unsyncable adalah hasil akhir backend (409), bukan undangan membuat ulang tanpa menghapus.
    expect(ok({ dubbing: dubbing(['unsyncable', 'skipped']) }).canStart).toBe(false);
    expect(ok({ dubbing: dubbing(['ok', 'failed', 'pending']) }).canStart).toBe(true);
  });
  it('bahasa provider: kosong tidak dibatasi, varian regional mengikuti bahasa dasar', () => {
    expect(ttsSupportsLanguage(tts(), 'id')).toBe(true);
    const limited = tts({ providers: [node(1, { ...local, languages: ['pt', 'en'] })] });
    expect(ttsSupportsLanguage(limited, 'pt-br')).toBe(true);
    expect(ttsSupportsLanguage(limited, 'id')).toBe(false);
  });
});

describe('perencana pilihan audio', () => {
  const plan = (o: object = {}) => planAudio({ rec: rec(), eff: eff(), dubbing: dubbing(), choice: 'dubbed', ...o });
  it('asli adalah perilaku lama: tanpa trek terpisah', () => {
    expect(plan({ choice: 'original' })).toEqual({ choice: 'original', src: null, canDub: true, note: null });
  });
  it('dubbing hanya dari manifest terkonfirmasi video+bahasa ini', () => {
    expect(plan().src).toBe('/api/media/m1/dubbing/audio?lang=id&v=9');
    // Ringkasan metadata yang tampak lengkap tidak cukup: tanpa konfirmasi GET, trek tidak ditawarkan.
    const unconfirmed = plan({ rec: rec({ dubbings: [info()] }), dubbing: null });
    expect([unconfirmed.choice, unconfirmed.canDub]).toEqual(['original', false]);
    expect(unconfirmed.note).toContain('Memutar audio asli');
    expect(plan({ dubbing: dubbing(['ok'], { target_language: 'en' }) }).canDub).toBe(false);
    expect(plan({ dubbing: dubbing(['ok'], { video_id: 'lain' }) }).canDub).toBe(false);
  });
  it('dimatikan atau tanpa trek jatuh ke asli dengan alasan', () => {
    expect(plan({ eff: eff({ dubbing_enabled: false }) }).note).toContain('dimatikan');
    const noTrack = plan({ dubbing: dubbing(['unsyncable', 'failed']) });
    expect([noTrack.choice, noTrack.src]).toEqual(['original', null]);
    expect(noTrack.note).toContain('tidak ada segmen dubbing yang masuk trek');
    expect(plan({ rec: rec({ browser_playable: false, playback_file: null }) }).note).toContain('belum bisa diputar');
  });
  it('ringkasan metadata dicari per bahasa', () => {
    expect(dubbingInfoFor(rec({ dubbings: [info(), info({ target_language: 'en' })] }), 'en')?.target_language).toBe('en');
    expect(dubbingInfoFor(rec(), 'id')).toBeNull();
  });
});

describe('ringkasan dan override dubbing', () => {
  it('hitungan dan ringkasan parsial dari manifest', () => {
    const d = dubbing(['ok', 'unsyncable', 'failed', 'skipped', 'pending']);
    expect(dubbingCounts(d)).toEqual({ total: 5, ok: 1, failed: 1, unsyncable: 1, skipped: 1, pending: 1 });
    expect(dubbingSummary(d)).toBe('1 dari 5 segmen didubbing ke Indonesia (mock), 1 tidak muat di slotnya, 1 gagal, 1 tanpa terjemahan, 1 belum selesai');
    expect(dubbingSummary(dubbing(['ok'], { voice: 'mock-tone' }))).toContain('suara mock-tone');
  });
  it('override dubbing per video menimpa global, terjemahan mati tetap mematikannya', () => {
    expect(applyOverrides(DEFAULT_OPTIONS, setOverride(null, 'dubbing_enabled', true)).dubbing_enabled).toBe(true);
    expect(DEFAULT_OPTIONS.dubbing_enabled).toBe(false);
    const off = effectiveOptions(applyOverrides({ ...DEFAULT_OPTIONS, dubbing_enabled: true }, setOverride(null, 'translation_enabled', false)));
    expect(off.dubbing_enabled).toBe(false);
  });
});

describe('koreksi drift trek dubbing', () => {
  it('di dalam toleransi dibiarkan, di luarnya audio digeser ke waktu video', () => {
    expect(driftCorrection(10, 10.2)).toBeNull();
    expect(driftCorrection(10, 9.75)).toBeNull();
    expect(driftCorrection(10, 9.5)).toBe(10);
    expect(driftCorrection(10, 12)).toBe(10);
    expect(driftCorrection(10, 10.1, 0.05)).toBe(10); // ambang ketat saat mulai diputar
  });
  it('waktu tidak valid tidak menghasilkan lompatan', () => {
    expect(driftCorrection(Number.NaN, 1)).toBeNull();
    expect(driftCorrection(1, Number.POSITIVE_INFINITY)).toBeNull();
  });
});

describe('rantai provider TTS (v0.6)', () => {
  const ok = (o: object = {}) => dubAvailability({ rec: rec(), eff: eff(), tts: tts(), job: undefined, dubbing: null, ...o });
  const realDubbing = (o: Partial<Dubbing> = {}) =>
    dubbing(['ok', 'ok'], {
      schema_version: 2, provider: 'local', provider_kind: 'local',
      providers: [{ id: 'local', name: 'Worker lokal', kind: 'local' }],
      segments: [0, 1].map((i) => ({ ...seg(i, 'ok'), provider: 'local' })), ...o,
    });
  it('utama mati, cadangan sehat: tetap bisa dimulai dan dikatakan; semua mati memblokir', () => {
    const a = ok({ tts: tts({ providers: [node(1, local, false, 'koneksi ditolak'), node(2, local2)] }) });
    expect(a.canStart).toBe(true);
    expect(a.note).toContain('Provider utama Worker lokal tidak dapat dijangkau');
    expect(a.note).toContain('cadangan Worker lokal kedua sehat');
    expect(ok({ tts: tts({ available: false, providers: [node(1, local, false, 'mati'), node(2, local2, false, 'mati juga')] }) }).reason).toContain('Semua provider');
  });
  it('bahasa dan suara harus dilayani provider yang sama', () => {
    const split = tts({ providers: [node(1, { ...local, languages: ['id'], voices: ['satu'] }), node(2, { ...local2, languages: ['en'], voices: ['dua'] })] });
    expect(ok({ tts: split, voice: 'dua' }).reason).toContain('sekaligus');
    expect(ok({ tts: split, voice: 'satu' }).canStart).toBe(true);
    // Suara hanya ada di cadangan yang sehat: utama sehat tidak memblokir.
    const fallbackVoice = tts({ providers: [node(1, { ...local, voices: ['satu'] }), node(2, { ...local2, voices: ['dua'] })] });
    const a = ok({ tts: fallbackVoice, voice: 'dua' });
    expect([a.canStart, a.note]).toEqual([true, expect.stringContaining('tidak mendukung pilihan ini')]);
  });
  it('selesai segar tetap selesai walau rantai nyata berubah; mock dan nyata berbeda', () => {
    // Hasil dibuat `local`, sekarang hanya `local2` yang terkonfigurasi: backend 409.
    expect(ok({ tts: tts({ providers: [node(1, local2)] }), dubbing: realDubbing() }).reason).toContain('sudah ada');
    // Trek hilang tetap boleh dibuat ulang, suara lain juga.
    expect(ok({ tts: tts({ providers: [node(1, local2)] }), dubbing: realDubbing({ track_file: null }) }).canStart).toBe(true);
    // Hasil tiruan tidak menahan provider nyata, dan hasil nyata tidak menahan mock.
    expect(ok({ tts: tts({ providers: [node(1, local)] }), dubbing: dubbing() }).canStart).toBe(true);
    expect(ok({ dubbing: realDubbing() }).canStart).toBe(true);
  });
  it('provenans segmen terpisah dari batas atas provider_kind', () => {
    const d = realDubbing({
      provider_kind: 'remote', // batas atas kepala berkas: ada provider remote terkonfigurasi
      providers: [{ id: 'local', name: 'Worker lokal', kind: 'local' }, { id: 'local2', name: 'Worker kedua', kind: 'remote' }],
      segments: [{ ...seg(0, 'ok'), provider: 'local' }, { ...seg(1, 'ok'), provider: 'local2' }, { ...seg(2, 'failed'), provider: 'local2' }],
    });
    expect(dubbingProvenance(d).map((x) => [x.id, x.count])).toEqual([['local', 1], ['local2', 1]]);
    expect(dubbingSummary(d)).toContain('(local + local2)');
    // V1 tanpa provider per segmen: provider tunggal kepala berkasnya.
    expect(dubbingProvenance(dubbing(['ok', 'ok'])).map((x) => [x.id, x.count])).toEqual([['mock', 2]]);
  });
});
