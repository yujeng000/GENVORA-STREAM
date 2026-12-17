// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { TranslationPanel } from './TranslationPanel';
import { DEFAULT_OPTIONS, effectiveOptions } from '../lib/options';
import type { Job, MediaRecord, TranslationProviderInfo, TranslationProviderStatus, TranslationStatus, VideoOverrides, VideoSettingsResponse } from '../types';

afterEach(cleanup);

const NONE: VideoOverrides = { translation_enabled: null, source_language: null, target_language: null, subtitle_mode: null };
const settings = (ov: Partial<VideoOverrides> = {}): VideoSettingsResponse => {
  const overrides = { ...NONE, ...ov };
  const g = DEFAULT_OPTIONS;
  const o = { ...g, ...Object.fromEntries(Object.entries(overrides).filter(([, v]) => v != null)) } as typeof g;
  return { global: g, overrides, effective: effectiveOptions(o) };
};
const rec = (o: Partial<MediaRecord> = {}) =>
  ({ id: 'm1', transcript: { language: 'en', segment_count: 3, duration: 5, model: 't', created_at: 1 }, translations: [], overrides: null, ...o }) as MediaRecord;
const trInfo = (o: Partial<TranslationProviderInfo> = {}): TranslationProviderInfo => ({ id: 'mock', name: 'Mock', kind: 'mock', supports_auto_detect: true, max_batch_items: 8, max_batch_chars: 100, languages: [], ...o });
const node = (priority: number, info: TranslationProviderInfo = trInfo(), available = true, reason: string | null = null): TranslationProviderStatus => ({
  priority, role: priority === 1 ? 'primary' : 'fallback', available, reason, checked_at: 100, timeout_secs: 120, provider: info,
});
const provider: TranslationStatus = { configured: true, available: true, reason: null, retries: 1, provider: trInfo(), providers: [node(1)] };
const noop = () => undefined;
const base = { rec: rec(), settings: settings(), provider, job: undefined as Job | undefined, onSave: noop, onTranslate: noop, onCancel: noop, onRetry: noop, onDelete: noop };

describe('TranslationPanel', () => {
  it('override per video: hanya field yang diubah dikirim, sisanya ikut global', () => {
    const onSave = vi.fn();
    render(<TranslationPanel {...base} onSave={onSave} />);
    fireEvent.change(screen.getByLabelText('Bahasa tujuan'), { target: { value: 'en' } });
    expect(onSave).toHaveBeenCalledWith({ ...NONE, target_language: 'en' });
    expect(screen.queryByText(/dubbing/i)).toBeNull(); // tidak ada saklar/panel dubbing per video
  });

  it('toggle translation per video: mati / ikuti global', () => {
    const onSave = vi.fn();
    const { rerender } = render(<TranslationPanel {...base} onSave={onSave} />);
    fireEvent.change(screen.getByLabelText('Terjemahan', { selector: 'select' }), { target: { value: 'off' } });
    expect(onSave).toHaveBeenLastCalledWith({ ...NONE, translation_enabled: false });
    rerender(<TranslationPanel {...base} settings={settings({ translation_enabled: false })} onSave={onSave} />);
    expect(screen.getAllByText(/dimatikan untuk video ini/).length).toBeGreaterThan(0);
    expect((screen.getByRole('button', { name: 'Terjemahkan' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(screen.getByLabelText('Terjemahan', { selector: 'select' }), { target: { value: '__follow__' } });
    expect(onSave).toHaveBeenLastCalledWith(NONE);
  });

  it('pilihan mode subtitle dan bahasa sumber', () => {
    const onSave = vi.fn();
    render(<TranslationPanel {...base} onSave={onSave} />);
    fireEvent.change(screen.getByLabelText('Subtitle'), { target: { value: 'off' } });
    expect(onSave).toHaveBeenLastCalledWith({ ...NONE, subtitle_mode: 'off' });
    fireEvent.change(screen.getByLabelText('Bahasa sumber'), { target: { value: 'ja' } });
    expect(onSave).toHaveBeenLastCalledWith({ ...NONE, source_language: 'ja' });
  });

  it('tombol terjemah memanggil aksi; provider tiruan ditandai', () => {
    const onTranslate = vi.fn();
    render(<TranslationPanel {...base} onTranslate={onTranslate} />);
    expect(screen.getByText(/tiruan/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Terjemahkan' }));
    expect(onTranslate).toHaveBeenCalledTimes(1);
  });

  it('indikator proses, batal', () => {
    const onCancel = vi.fn();
    const job = { id: 'j1', kind: 'translate', status: 'running', progress: 0.4 } as Job;
    render(<TranslationPanel {...base} job={job} onCancel={onCancel} />);
    expect(screen.getByText('Menerjemahkan 40%')).toBeTruthy();
    expect(screen.getByRole('progressbar').getAttribute('aria-valuenow')).toBe('40');
    fireEvent.click(screen.getByRole('button', { name: 'Batalkan' }));
    expect(onCancel).toHaveBeenCalledWith('j1');
  });

  it('gagal: pesan error jelas + coba lagi', () => {
    const onRetry = vi.fn();
    const job = { id: 'j2', kind: 'translate', status: 'failed', progress: 0.3, error: '1 dari 3 segmen gagal diterjemahkan.' } as Job;
    render(<TranslationPanel {...base} job={job} onRetry={onRetry} />);
    expect(screen.getByRole('alert').textContent).toContain('1 dari 3 segmen gagal');
    fireEvent.click(screen.getByRole('button', { name: 'Coba lagi' }));
    expect(onRetry).toHaveBeenCalledWith('j2');
  });

  it('selesai: ringkasan, unduhan bilingual, hapus butuh konfirmasi', () => {
    const onDelete = vi.fn();
    const r = rec({ translations: [{ source_language: 'en', target_language: 'id', provider: 'mock', providers: [], segment_count: 3, translated_count: 3, failed_count: 0, updated_at: 9 }] });
    const job = { id: 'j3', kind: 'translate', status: 'succeeded', progress: 1 } as Job;
    render(<TranslationPanel {...base} rec={r} job={job} onDelete={onDelete} />);
    expect(screen.getByText(/3 dari 3 segmen diterjemahkan ke Indonesia/)).toBeTruthy();
    expect(screen.getByText('SRT bilingual').getAttribute('href')).toBe('/api/media/m1/subtitle.srt?mode=both&lang=id&v=9');
    fireEvent.click(screen.getByRole('button', { name: 'Hapus terjemahan' }));
    expect(onDelete).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Ya, hapus terjemahan' }));
    expect(onDelete).toHaveBeenCalledWith('id');
  });

  it('provider belum dikonfigurasi: tidak menjanjikan fitur', () => {
    const p: TranslationStatus = { configured: false, available: false, provider: null, providers: [], retries: 1, reason: 'Provider terjemahan belum dikonfigurasi (GENVORA_TRANSLATION_PROVIDER).' };
    render(<TranslationPanel {...base} provider={p} />);
    expect((screen.getByRole('button', { name: 'Terjemahkan' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/belum dikonfigurasi/)).toBeTruthy();
  });

  it('galat penyimpanan ditampilkan', () => {
    render(<TranslationPanel {...base} error="Pengaturan video tidak tersimpan: Kode bahasa tujuan tidak valid" />);
    expect(screen.getByRole('alert').textContent).toContain('tidak tersimpan');
  });

  it('utama mati, cadangan sehat: tombol tetap aktif dan alasannya dikatakan', () => {
    const hymt3 = trInfo({ id: 'hymt3', name: 'Hy-MT3', kind: 'local' });
    const nllb = trInfo({ id: 'nllb', name: 'NLLB', kind: 'local' });
    const chain: TranslationStatus = { ...provider, provider: hymt3, providers: [node(1, hymt3, false, 'koneksi ditolak'), node(2, nllb)] };
    const { rerender } = render(<TranslationPanel {...base} provider={chain} />);
    expect((screen.getByRole('button', { name: 'Terjemahkan' }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByText(/cadangan NLLB sehat/)).toBeTruthy();
    expect(screen.queryByText(/tiruan/)).toBeNull();
    // Keduanya mati: tombol mati, bukan menjanjikan cadangan.
    rerender(<TranslationPanel {...base} provider={{ ...chain, available: false, providers: [node(1, hymt3, false, 'mati'), node(2, nllb, false, 'mati juga')] }} />);
    expect((screen.getByRole('button', { name: 'Terjemahkan' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText(/Semua provider/)).toBeTruthy();
  });

  it('provider remote dalam rantai diperingatkan walau bukan yang utama', () => {
    const hymt3 = trInfo({ id: 'hymt3', name: 'Hy-MT3', kind: 'local' });
    const jauh = trInfo({ id: 'libretranslate', name: 'LibreTranslate', kind: 'remote' });
    render(<TranslationPanel {...base} provider={{ ...provider, provider: hymt3, providers: [node(1, hymt3), node(2, jauh)] }} />);
    expect(screen.getByText(/teks transkrip dikirim lewat jaringan bila provider itu yang dipakai/)).toBeTruthy();
  });
});
