// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { DubbingPanel } from './DubbingPanel';
import { planAudio, type AudioChoice } from '../lib/dubbing';
import { applyOverrides, DEFAULT_OPTIONS, effectiveOptions } from '../lib/options';
import type { DubbedSegmentStatus, Dubbing, Job, MediaRecord, ProcessingOptions, TtsProviderInfo, TtsProviderStatus, TtsStatus, VideoOverrides, VideoSettingsResponse } from '../types';

afterEach(cleanup);

const NONE: VideoOverrides = { translation_enabled: null, dubbing_enabled: null, source_language: null, target_language: null, subtitle_mode: null };
const settings = (ov: Partial<VideoOverrides> = {}, g: Partial<ProcessingOptions> = {}): VideoSettingsResponse => {
  const overrides = { ...NONE, ...ov };
  const global = { ...DEFAULT_OPTIONS, dubbing_enabled: true, ...g };
  return { global, overrides, effective: effectiveOptions(applyOverrides(global, overrides)) };
};
const rec = (o: Partial<MediaRecord> = {}) =>
  ({
    id: 'm1', browser_playable: true, playback_file: null, transcript: { language: 'en', segment_count: 3, duration: 9, model: 't', created_at: 1 },
    translations: [{ source_language: 'en', target_language: 'id', provider: 'mock', providers: [], segment_count: 3, translated_count: 3, failed_count: 0, updated_at: 7 }],
    dubbings: [], overrides: null, ...o,
  }) as MediaRecord;
const seg = (id: number, status: DubbedSegmentStatus, error: string | null = null) => ({
  id, video_id: 'm1', start: id * 3, end: id * 3 + 3, slot_start: id * 3, slot_end: id * 3 + 3, text: `Asli ${id}`,
  translation: status === 'skipped' ? null : `[id] Asli ${id}`, status, error,
  audio_file: status === 'ok' ? `seg-${id}.wav` : null, audio_duration_secs: status === 'ok' ? 1 : null, tempo: status === 'ok' ? 1 : null, provider: null,
});
const dubbing = (o: Partial<Dubbing> = {}): Dubbing => ({
  schema_version: 1, video_id: 'm1', source_language: 'en', target_language: 'id', provider: 'mock', providers: [], provider_kind: 'mock',
  voice: null, fingerprint: 'f', created_at: 1, updated_at: 9, track_file: 'dubbing.id.m4a', track_duration_secs: 9,
  segments: [seg(0, 'ok'), seg(1, 'ok'), seg(2, 'ok')], ...o,
});
const ttsInfo = (o: Partial<TtsProviderInfo> = {}): TtsProviderInfo => ({ id: 'mock', name: 'Mock (tiruan, nada saja - bukan suara)', kind: 'mock', languages: [], voices: ['mock-tone'], ...o });
const node = (priority: number, info: TtsProviderInfo = ttsInfo(), available = true, reason: string | null = null): TtsProviderStatus => ({
  priority, role: priority === 1 ? 'primary' : 'fallback', available, reason, checked_at: 100, timeout_secs: 60, provider: info,
});
const tts: TtsStatus = { configured: true, available: true, default_voice: null, retries: 1, reason: null, provider: ttsInfo(), providers: [node(1)] };
const noop = () => undefined;
const job = (o: Partial<Job>): Job => ({ id: 'j1', kind: 'dub', media_id: 'm1', status: 'queued', progress: 0, error: null, params: { target: 'id', voice: null }, attempts: 0, created_at: 1, updated_at: 1, ...o });
const base = {
  rec: rec(), settings: settings(), tts, job: undefined as Job | undefined, dubbing: null as Dubbing | null, dubbingChecked: true,
  audio: planAudio({ rec: rec(), eff: settings().effective, dubbing: null, choice: 'original' }),
  onSave: noop, onAudioChoice: noop, onCreate: noop, onCancel: noop, onRetry: noop, onDelete: noop,
};
const withTrack = (choice: AudioChoice, d: Dubbing = dubbing(), s = settings()) => ({
  ...base, settings: s, dubbing: d, audio: planAudio({ rec: base.rec, eff: s.effective, dubbing: d, choice }),
});

describe('DubbingPanel', () => {
  it('mock ditandai nada tiruan bukan suara; buat dubbing mengirim suara pilihan', () => {
    const onCreate = vi.fn();
    render(<DubbingPanel {...base} onCreate={onCreate} />);
    expect(screen.getByText(/nada tiruan, bukan suara/)).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Dubbing' }) as HTMLButtonElement).disabled).toBe(true); // belum ada trek terkonfirmasi
    fireEvent.change(screen.getByLabelText('Suara'), { target: { value: 'mock-tone' } });
    fireEvent.click(screen.getByRole('button', { name: 'Buat dubbing' }));
    expect(onCreate).toHaveBeenCalledWith('mock-tone');
  });

  it('pilihan suara hanya bila provider membatasinya', () => {
    const worker = ttsInfo({ id: 'local', name: 'Lokal', kind: 'local', voices: [] });
    const local: TtsStatus = { ...tts, provider: worker, providers: [node(1, worker)] };
    render(<DubbingPanel {...base} tts={local} />);
    expect(screen.queryByLabelText('Suara')).toBeNull();
    expect(screen.queryByText(/nada tiruan/)).toBeNull();
  });

  it('override dubbing per video: hanya field itu dikirim, lalu ikuti global', () => {
    const onSave = vi.fn();
    const { rerender } = render(<DubbingPanel {...base} onSave={onSave} />);
    fireEvent.change(screen.getByLabelText('Dubbing', { selector: 'select' }), { target: { value: 'off' } });
    expect(onSave).toHaveBeenLastCalledWith({ ...NONE, dubbing_enabled: false });
    rerender(<DubbingPanel {...base} settings={settings({ dubbing_enabled: false })} onSave={onSave} />);
    expect((screen.getByRole('button', { name: 'Buat dubbing' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/Dubbing dimatikan untuk video ini\. Nyalakan/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Dubbing', { selector: 'select' }), { target: { value: '__follow__' } });
    expect(onSave).toHaveBeenLastCalledWith(NONE);
  });

  it('provider belum dikonfigurasi dan tanpa terjemahan: tidak menjanjikan fitur', () => {
    const p: TtsStatus = { configured: false, available: false, provider: null, providers: [], default_voice: null, retries: 1, reason: 'Provider TTS belum dikonfigurasi (GENVORA_TTS_PROVIDER).' };
    const { rerender } = render(<DubbingPanel {...base} tts={p} />);
    expect((screen.getByRole('button', { name: 'Buat dubbing' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/belum dikonfigurasi/)).toBeTruthy();
    rerender(<DubbingPanel {...base} rec={rec({ translations: [] })} />);
    expect(screen.getByText(/Buat terjemahan ke Indonesia dulu/)).toBeTruthy();
  });

  it('indikator proses dan batal', () => {
    const onCancel = vi.fn();
    render(<DubbingPanel {...base} job={job({ status: 'running', progress: 0.4 })} onCancel={onCancel} />);
    expect(screen.getByText('Mendubbing 40%')).toBeTruthy();
    expect(screen.getByRole('progressbar').getAttribute('aria-valuenow')).toBe('40');
    expect(screen.queryByRole('button', { name: 'Buat dubbing' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Batalkan' }));
    expect(onCancel).toHaveBeenCalledWith('j1');
  });

  it('selesai: pilih Dubbing, lalu kontrol kembali ke audio asli yang jelas', () => {
    const onAudioChoice = vi.fn();
    const done = job({ id: 'j3', status: 'succeeded', progress: 1 });
    const { rerender } = render(<DubbingPanel {...withTrack('original')} job={done} onAudioChoice={onAudioChoice} />);
    expect(screen.getByText(/Selesai\. 3 dari 3 segmen didubbing ke Indonesia/)).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Buat dubbing' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Dubbing' }));
    expect(onAudioChoice).toHaveBeenLastCalledWith('dubbed');
    rerender(<DubbingPanel {...withTrack('dubbed')} job={done} onAudioChoice={onAudioChoice} />);
    expect(screen.getByRole('button', { name: 'Dubbing' }).getAttribute('aria-pressed')).toBe('true');
    expect(screen.getByText(/subtitle tetap mengikuti pengaturan Anda/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Kembali ke audio asli' }));
    expect(onAudioChoice).toHaveBeenLastCalledWith('original');
  });

  it('gagal parsial: pesan job, coba lagi, unsyncable fallback subtitle, error segmen tampil', () => {
    const onRetry = vi.fn();
    const d = dubbing({ segments: [seg(0, 'ok'), seg(1, 'unsyncable', 'Audio 5,0 dtk tidak muat di slot 3,0 dtk'), seg(2, 'failed', 'Provider TTS tidak tersedia')] });
    render(<DubbingPanel {...withTrack('original', d)} job={job({ id: 'j2', status: 'failed', progress: 0.8, error: '1 dari 3 segmen gagal didubbing. Hasil yang valid sudah disimpan (termasuk trek parsial).' })} onRetry={onRetry} />);
    expect(screen.getByRole('alert').textContent).toContain('1 dari 3 segmen gagal');
    expect(screen.getByText(/masih parsial/)).toBeTruthy();
    expect(screen.getByText(/hening di trek dubbing dan teksnya tampil lewat subtitle/)).toBeTruthy();
    expect(screen.getByText(/tidak muat di slot 3,0 dtk/)).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Dubbing' }) as HTMLButtonElement).disabled).toBe(false); // trek parsial tetap bisa diputar
    fireEvent.click(screen.getByRole('button', { name: 'Coba lagi' }));
    expect(onRetry).toHaveBeenCalledWith('j2');
  });

  it('subtitle mati: segmen unsyncable diperingatkan tidak akan terlihat', () => {
    const d = dubbing({ segments: [seg(0, 'ok'), seg(1, 'unsyncable', 'terlalu panjang')] });
    render(<DubbingPanel {...withTrack('original', d, settings({ subtitle_mode: 'off' }))} />);
    expect(screen.getByText(/subtitle sedang dimatikan/)).toBeTruthy();
  });

  it('ringkasan lama tanpa konfirmasi tidak ditawarkan sebagai trek', () => {
    const r = rec({
      dubbings: [{ target_language: 'id', provider: 'mock', providers: [], provider_kind: 'mock', voice: null, segment_count: 3, dubbed_count: 3, failed_count: 0, unsyncable_count: 0, skipped_count: 0, pending_count: 0, has_track: true, track_duration_secs: 9, updated_at: 9 }],
    });
    render(<DubbingPanel {...base} rec={r} />);
    expect(screen.getByText(/sudah tidak berlaku/)).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Dubbing' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Buat dubbing' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('hapus butuh dua langkah', () => {
    const onDelete = vi.fn();
    render(<DubbingPanel {...withTrack('dubbed')} onDelete={onDelete} />);
    fireEvent.click(screen.getByRole('button', { name: 'Hapus dubbing' }));
    expect(onDelete).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Ya, hapus dubbing' }));
    expect(onDelete).toHaveBeenCalledWith('id');
  });

  it('utama mati, cadangan sehat: dubbing tetap bisa dibuat dan dikatakan', () => {
    const worker = ttsInfo({ id: 'local', name: 'Worker lokal', kind: 'local', voices: [] });
    const kedua = ttsInfo({ id: 'local2', name: 'Worker kedua', kind: 'local', voices: [] });
    render(<DubbingPanel {...base} tts={{ ...tts, provider: worker, providers: [node(1, worker, false, 'koneksi ditolak'), node(2, kedua)] }} />);
    expect((screen.getByRole('button', { name: 'Buat dubbing' }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByText(/cadangan Worker kedua sehat/)).toBeTruthy();
    expect(screen.queryByLabelText('Suara')).toBeNull(); // worker tidak membatasi suara
  });

  it('hasil campuran menyebut penghasil segmennya', () => {
    const worker = ttsInfo({ id: 'local', name: 'Worker lokal', kind: 'local', voices: [] });
    const kedua = ttsInfo({ id: 'local2', name: 'Worker kedua', kind: 'local', voices: [] });
    const d = dubbing({
      schema_version: 2, provider: 'local', provider_kind: 'local',
      providers: [{ id: 'local', name: 'Worker lokal', kind: 'local' }, { id: 'local2', name: 'Worker kedua', kind: 'local' }],
      segments: [{ ...seg(0, 'ok'), provider: 'local' }, { ...seg(1, 'ok'), provider: 'local2' }, { ...seg(2, 'ok'), provider: 'local2' }],
    });
    render(<DubbingPanel {...withTrack('original', d)} tts={{ ...tts, provider: worker, providers: [node(1, worker), node(2, kedua)] }} />);
    expect(screen.getByText(/Campuran provider: Worker lokal 1 segmen, Worker kedua 2 segmen/)).toBeTruthy();
    // Selesai tetap selesai: tombol mati walau hasilnya campuran.
    expect((screen.getByRole('button', { name: 'Buat dubbing' }) as HTMLButtonElement).disabled).toBe(true);
  });
});
