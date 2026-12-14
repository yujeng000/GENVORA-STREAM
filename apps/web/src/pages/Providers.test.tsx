// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ProvidersView } from './Providers';
import type { ProviderAttempt, ProvidersResponse, TranslationProviderInfo, TranslationProviderStatus, TtsProviderInfo, TtsProviderStatus } from '../types';

afterEach(cleanup);

const trInfo = (o: Partial<TranslationProviderInfo> = {}): TranslationProviderInfo => ({
  id: 'hymt3', name: 'Hy-MT3', kind: 'local', supports_auto_detect: false, max_batch_items: 1, max_batch_chars: 2000, languages: ['id', 'en'], ...o,
});
const trNode = (priority: number, provider: TranslationProviderInfo, available = true, reason: string | null = null): TranslationProviderStatus => ({
  priority, role: priority === 1 ? 'primary' : 'fallback', available, reason, checked_at: 1_700_000_000, timeout_secs: 120, provider,
});
const ttsInfo = (o: Partial<TtsProviderInfo> = {}): TtsProviderInfo => ({ id: 'local', name: 'Worker lokal', kind: 'local', languages: [], voices: [], ...o });
const ttsNode = (priority: number, provider: TtsProviderInfo, available = true, reason: string | null = null): TtsProviderStatus => ({
  priority, role: priority === 1 ? 'primary' : 'fallback', available, reason, checked_at: 1_700_000_000, timeout_secs: 60, provider,
});

const data = (o: Partial<ProvidersResponse> = {}): ProvidersResponse => ({
  version: '0.6.0',
  job_concurrency: 2,
  provider_retry_backoff_ms: 1000,
  jobs: { queued: 3, running: 1, succeeded: 9, failed: 2, cancelled: 0 },
  translation: {
    configured: true, available: true, retries: 1, reason: null, provider: trInfo(),
    providers: [trNode(1, trInfo(), false, 'Provider terjemahan tidak tersedia: koneksi ditolak'), trNode(2, trInfo({ id: 'nllb', name: 'NLLB', supports_auto_detect: true, max_batch_items: 16, languages: [] }))],
  },
  tts: { configured: true, available: true, retries: 2, reason: null, default_voice: 'suara-satu', provider: ttsInfo(), providers: [ttsNode(1, ttsInfo())] },
  ...o,
});

const attempt = (o: Partial<ProviderAttempt> = {}): ProviderAttempt => ({
  id: 1, created_at: 1_700_000_100, job_id: 'j1', media_id: 'm1', capability: 'translation', provider: 'hymt3', attempt: 2,
  outcome: 'failed', error_class: 'unavailable', items: 4, succeeded: 0, duration_ms: 1500, error: 'koneksi ditolak', ...o,
});

const noop = () => undefined;
const base = { data: data(), history: [] as ProviderAttempt[], capability: '' as const, onCapability: noop, onRefresh: noop };

describe('halaman Provider', () => {
  it('ringkasan sistem, hitungan job, dan biaya yang tidak dikarang', () => {
    render(<ProvidersView {...base} />);
    expect(screen.getByText('0.6.0')).toBeTruthy();
    expect(screen.getByText('1000 ms, digandakan tiap retry')).toBeTruthy();
    expect(screen.getByText('Berjalan: 1')).toBeTruthy();
    expect(screen.getByText('Menunggu antrean: 3')).toBeTruthy();
    expect(screen.getByText(/Biaya dan kuota tidak tersedia/)).toBeTruthy();
  });

  it('rantai terurut dengan peran, health, alasan, batas waktu, dan kemampuan nyata', () => {
    render(<ProvidersView {...base} />);
    expect(screen.getByText('1. Hy-MT3')).toBeTruthy();
    expect(screen.getByText('2. NLLB')).toBeTruthy();
    expect(screen.getAllByText('Utama').length).toBe(2); // terjemahan dan TTS
    expect(screen.getByText('Cadangan')).toBeTruthy();
    expect(screen.getByText('Tidak dapat dijangkau')).toBeTruthy();
    expect(screen.getByText(/koneksi ditolak/)).toBeTruthy();
    expect(screen.getAllByText(/batas waktu 120 dtk per panggilan/).length).toBe(2);
    expect(screen.getByText('id, en')).toBeTruthy();
    // Daftar bahasa kosong tidak dijual sebagai semua bahasa.
    expect(screen.getAllByText(/bukan jaminan semua bahasa/).length).toBe(2);
    expect(screen.getByText('Tidak didukung')).toBeTruthy(); // deteksi otomatis Hy-MT3
    expect(screen.getByText('16 segmen · 2000 karakter')).toBeTruthy();
    expect(screen.getByText(/Suara bawaan: suara-satu/)).toBeTruthy();
    expect(screen.getByText(/di-cache backend sekitar 5 detik/)).toBeTruthy();
  });

  it('mock ditandai tiruan dan provider remote diperingatkan', () => {
    const mock = data({
      tts: { configured: true, available: true, retries: 1, reason: null, default_voice: null, provider: ttsInfo({ id: 'mock', name: 'Mock', kind: 'mock', voices: ['mock-tone'] }), providers: [ttsNode(1, ttsInfo({ id: 'mock', name: 'Mock', kind: 'mock', voices: ['mock-tone'] }))] },
      translation: { configured: true, available: true, retries: 1, reason: null, provider: trInfo({ kind: 'remote' }), providers: [trNode(1, trInfo({ kind: 'remote' }))] },
    });
    render(<ProvidersView {...base} data={mock} />);
    expect(screen.getByText(/nada tiruan, bukan suara/)).toBeTruthy();
    expect(screen.getByText(/teks transkrip dikirim lewat jaringan/)).toBeTruthy();
    expect(screen.getByText('mock-tone')).toBeTruthy();
  });

  it('belum dikonfigurasi: nama env persis, tanpa form rahasia', () => {
    const kosong = data({
      translation: { configured: false, available: false, retries: 1, provider: null, providers: [], reason: 'Provider terjemahan belum dikonfigurasi (GENVORA_TRANSLATION_PROVIDER atau GENVORA_TRANSLATION_PROVIDERS).' },
      tts: { configured: false, available: false, retries: 1, provider: null, providers: [], default_voice: null, reason: 'Provider TTS belum dikonfigurasi (GENVORA_TTS_PROVIDER atau GENVORA_TTS_PROVIDERS).' },
    });
    const { container } = render(<ProvidersView {...base} data={kosong} />);
    for (const env of ['GENVORA_TRANSLATION_PROVIDERS', 'GENVORA_TRANSLATION_HYMT3_URL', 'GENVORA_TTS_PROVIDERS', 'GENVORA_TTS_LOCAL2_URL', 'GENVORA_TTS_VOICE']) {
      expect(container.textContent).toContain(env);
    }
    expect(container.querySelector('input')).toBeNull(); // tidak ada form kunci API
    expect(screen.queryByText('Sehat')).toBeNull();
  });

  it('backend tidak terjangkau berbeda dari belum dikonfigurasi', () => {
    render(<ProvidersView {...base} data={null} history={null} error="Backend tidak dapat dihubungi. Pastikan genvora-core sedang berjalan." />);
    expect(screen.getByRole('alert').textContent).toContain('tidak dapat dihubungi');
    expect(screen.queryByText(/GENVORA_TTS_PROVIDERS/)).toBeNull();
    expect(screen.getByRole('button', { name: 'Periksa ulang' })).toBeTruthy();
  });

  it('riwayat percobaan, saringan jenis, dan periksa ulang', () => {
    const onCapability = vi.fn();
    const onRefresh = vi.fn();
    const history = [
      attempt(),
      attempt({ id: 2, capability: 'tts', provider: 'local', attempt: 1, outcome: 'succeeded', error_class: null, items: 1, succeeded: 1, duration_ms: 250, error: null }),
    ];
    render(<ProvidersView {...base} history={history} onCapability={onCapability} onRefresh={onRefresh} />);
    expect(screen.getByText(/percobaan ke-2/)).toBeTruthy();
    expect(screen.getByText('Gagal · tidak tersedia')).toBeTruthy();
    expect(screen.getByText(/0 dari 4 item berhasil · 1,5 dtk/)).toBeTruthy();
    expect(screen.getByText('Berhasil')).toBeTruthy();
    expect(screen.getByText(/1 dari 1 item berhasil · 250 ms/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText('Jenis'), { target: { value: 'tts' } });
    expect(onCapability).toHaveBeenCalledWith('tts');
    fireEvent.click(screen.getByRole('button', { name: 'Periksa ulang' }));
    expect(onRefresh).toHaveBeenCalledTimes(1);
  });

  it('riwayat kosong dan galat riwayat dikatakan apa adanya', () => {
    const { rerender } = render(<ProvidersView {...base} capability="tts" />);
    expect(screen.getByText('Belum ada percobaan tercatat untuk TTS.')).toBeTruthy();
    rerender(<ProvidersView {...base} history={null} historyError="Riwayat tidak dapat dimuat." />);
    expect(screen.getByRole('alert').textContent).toContain('Riwayat tidak dapat dimuat');
  });
});
