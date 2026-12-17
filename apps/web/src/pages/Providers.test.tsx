// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ProvidersView } from './Providers';
import type { ModuleStatus, ModulesResponse, ProviderAttempt, ProvidersResponse, TranslationProviderInfo, TranslationProviderStatus } from '../types';

afterEach(cleanup);

const trInfo = (o: Partial<TranslationProviderInfo> = {}): TranslationProviderInfo => ({
  id: 'hymt3', name: 'Hy-MT3', kind: 'local', supports_auto_detect: false, max_batch_items: 1, max_batch_chars: 2000, languages: ['id', 'en'], ...o,
});
const trNode = (priority: number, provider: TranslationProviderInfo, available = true, reason: string | null = null): TranslationProviderStatus => ({
  priority, role: priority === 1 ? 'primary' : 'fallback', available, reason, checked_at: 1_700_000_000, timeout_secs: 120, provider,
});
const data = (o: Partial<ProvidersResponse> = {}): ProvidersResponse => ({
  version: '0.8.0',
  job_concurrency: 2,
  provider_retry_backoff_ms: 1000,
  jobs: { queued: 3, running: 1, succeeded: 9, failed: 2, cancelled: 0 },
  translation: {
    configured: true, available: true, retries: 1, reason: null, provider: trInfo(),
    providers: [trNode(1, trInfo(), false, 'Provider terjemahan tidak tersedia: koneksi ditolak'), trNode(2, trInfo({ id: 'nllb', name: 'NLLB', supports_auto_detect: true, max_batch_items: 16, languages: [] }))],
  },
  ...o,
});

const attempt = (o: Partial<ProviderAttempt> = {}): ProviderAttempt => ({
  id: 1, created_at: 1_700_000_100, job_id: 'j1', media_id: 'm1', capability: 'translation', provider: 'hymt3', attempt: 2,
  outcome: 'failed', error_class: 'unavailable', items: 4, succeeded: 0, duration_ms: 1500, error: 'koneksi ditolak', ...o,
});

const noop = () => undefined;
const moduleStatus = (o: Partial<ModuleStatus> = {}): ModuleStatus => ({
  id: 'whisper', name: 'Whisper — transkripsi', control: 'managed', state: 'ready', ready: true,
  endpoint: '127.0.0.1:8765', detail: 'whisper.cpp · ggml-large-v3-turbo', started_at: 1_700_000_000,
  starting_for_secs: null, pid: 1234, active_work: { running: 0, queued: 0, assisted_sessions: 0 },
  can_start: false, can_stop: true, can_restart: true, reason: null, ...o,
});
const modulesData = (modules: ModuleStatus[], supervisor_active = true): ModulesResponse => ({ supervisor_active, modules });
const moduleProps = (data: ModulesResponse | null, o: Record<string, unknown> = {}) => ({
  data, onStartAll: noop, onAction: noop, onConfirm: noop, onCancelConfirm: noop, onToggleLogs: noop, ...o,
});
const base = { data: data(), history: [] as ProviderAttempt[], onRefresh: noop };

describe('halaman Provider', () => {
  it('ringkasan sistem, hitungan job, dan biaya yang tidak dikarang', () => {
    render(<ProvidersView {...base} />);
    expect(screen.getByText('0.8.0')).toBeTruthy();
    expect(screen.getByText('1000 ms, digandakan tiap retry')).toBeTruthy();
    expect(screen.getByText('Berjalan: 1')).toBeTruthy();
    expect(screen.getByText('Menunggu antrean: 3')).toBeTruthy();
    expect(screen.getByText(/Biaya dan kuota tidak tersedia/)).toBeTruthy();
  });

  it('rantai terurut dengan peran, health, alasan, batas waktu, dan kemampuan nyata', () => {
    render(<ProvidersView {...base} />);
    expect(screen.getByText('1. Hy-MT3')).toBeTruthy();
    expect(screen.getByText('2. NLLB')).toBeTruthy();
    expect(screen.getAllByText('Utama').length).toBe(1); // hanya rantai terjemahan
    expect(screen.getByText('Cadangan')).toBeTruthy();
    expect(screen.getByText('Tidak dapat dijangkau')).toBeTruthy();
    expect(screen.getByText(/koneksi ditolak/)).toBeTruthy();
    expect(screen.getAllByText(/batas waktu 120 dtk per panggilan/).length).toBe(2);
    expect(screen.getByText('id, en')).toBeTruthy();
    // Daftar bahasa kosong tidak dijual sebagai semua bahasa.
    expect(screen.getAllByText(/bukan jaminan semua bahasa/).length).toBe(1);
    expect(screen.getByText('Tidak didukung')).toBeTruthy(); // deteksi otomatis Hy-MT3
    expect(screen.getByText('16 segmen · 2000 karakter')).toBeTruthy();
    expect(screen.getByText(/di-cache backend sekitar 5 detik/)).toBeTruthy();
  });

  it('mock ditandai tiruan dan provider remote diperingatkan; tidak ada rantai TTS', () => {
    const mock = data({
      translation: { configured: true, available: true, retries: 1, reason: null, provider: trInfo({ id: 'mock', name: 'Mock', kind: 'mock' }), providers: [trNode(1, trInfo({ id: 'mock', name: 'Mock', kind: 'mock' }))] },
    });
    const { container, rerender } = render(<ProvidersView {...base} data={mock} />);
    expect(screen.getByText(/bukan terjemahan sungguhan/)).toBeTruthy();
    expect(container.textContent).not.toMatch(/TTS|dubbing/i);
    const remote = data({
      translation: { configured: true, available: true, retries: 1, reason: null, provider: trInfo({ kind: 'remote' }), providers: [trNode(1, trInfo({ kind: 'remote' }))] },
    });
    rerender(<ProvidersView {...base} data={remote} />);
    expect(screen.getByText(/teks transkrip dikirim lewat jaringan/)).toBeTruthy();
  });

  it('belum dikonfigurasi: nama env persis, tanpa form rahasia', () => {
    const kosong = data({
      translation: { configured: false, available: false, retries: 1, provider: null, providers: [], reason: 'Provider terjemahan belum dikonfigurasi (GENVORA_TRANSLATION_PROVIDER atau GENVORA_TRANSLATION_PROVIDERS).' },
    });
    const { container } = render(<ProvidersView {...base} data={kosong} />);
    for (const env of ['GENVORA_TRANSLATION_PROVIDERS', 'GENVORA_TRANSLATION_HYMT3_URL']) {
      expect(container.textContent).toContain(env);
    }
    expect(container.textContent).not.toContain('GENVORA_TTS');
    expect(container.querySelector('input')).toBeNull(); // tidak ada form kunci API
    expect(screen.queryByText('Sehat')).toBeNull();
  });

  it('backend tidak terjangkau berbeda dari belum dikonfigurasi', () => {
    render(<ProvidersView {...base} data={null} history={null} error="Backend tidak dapat dihubungi. Pastikan genvora-core sedang berjalan." />);
    expect(screen.getByRole('alert').textContent).toContain('tidak dapat dihubungi');
    expect(screen.queryByText(/GENVORA_TRANSLATION_PROVIDERS/)).toBeNull();
    expect(screen.getByRole('button', { name: 'Periksa ulang' })).toBeTruthy();
  });

  it('riwayat percobaan terjemahan dan periksa ulang, tanpa saringan TTS', () => {
    const onRefresh = vi.fn();
    const history = [
      attempt(),
      attempt({ id: 2, provider: 'nllb', attempt: 1, outcome: 'succeeded', error_class: null, items: 1, succeeded: 1, duration_ms: 250, error: null }),
    ];
    render(<ProvidersView {...base} history={history} onRefresh={onRefresh} />);
    expect(screen.getByText(/percobaan ke-2/)).toBeTruthy();
    expect(screen.getByText('Gagal · tidak tersedia')).toBeTruthy();
    expect(screen.getByText(/0 dari 4 item berhasil · 1,5 dtk/)).toBeTruthy();
    expect(screen.getByText('Berhasil')).toBeTruthy();
    expect(screen.getByText(/1 dari 1 item berhasil · 250 ms/)).toBeTruthy();
    expect(screen.queryByLabelText('Jenis')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Periksa ulang' }));
    expect(onRefresh).toHaveBeenCalledTimes(1);
  });


  it('panel Modul & mesin menampilkan kontrol nyata tanpa optimistic UI', () => {
    const onAction = vi.fn();
    const modules = modulesData([
      moduleStatus(),
      moduleStatus({ id: 'hymt3', name: 'Hy-MT3 — terjemahan', state: 'stopped', ready: false, endpoint: '127.0.0.1:8081', detail: 'Model hy-mt3', pid: null, can_start: true, can_stop: false, can_restart: false, reason: 'Dimatikan dari panel untuk sesi ini.' }),
      moduleStatus({ id: 'cloud', name: 'GenVora-Cloud — TeraBox', state: 'external', endpoint: '127.0.0.1:8780', detail: 'v1.0.0 · protokol 1', pid: null, can_stop: false, can_restart: false, reason: 'Proses ini dimulai dari terminal lama.' }),
      moduleStatus({ id: 'ollama', name: 'Ollama — terjemahan', control: 'status_only', state: 'ready', endpoint: '127.0.0.1:11434', detail: 'Layanan eksternal; hanya status.', pid: null, can_stop: false, can_restart: false }),
      moduleStatus({ id: 'application', name: 'Aplikasi GenVora', control: 'status_only', state: 'ready', endpoint: null, detail: 'Core dan web tidak dimatikan dari panel.', pid: null, can_stop: false, can_restart: false }),
      moduleStatus({ id: 'tools', name: 'Alat per job', control: 'status_only', state: 'status_only', ready: false, endpoint: null, detail: 'FFmpeg tersedia · FFprobe tersedia', pid: null, can_stop: false, can_restart: false }),
    ]);
    const { container } = render(<ProvidersView {...base} modules={moduleProps(modules, { onAction })} />);
    expect(screen.getByRole('heading', { name: 'Modul & mesin' })).toBeTruthy();
    expect(container.textContent).toMatch(/Siap berarti prosesnya hidup/);
    expect(screen.getByText('Jalan dari luar GenVora')).toBeTruthy();
    expect(screen.getByText('Hanya status')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Nyalakan semua' })).toBeTruthy();
    const whisperRow = container.querySelector('[data-module-id="whisper"]')!;
    expect(whisperRow.textContent).toContain('Siap');
    fireEvent.click(screen.getByRole('button', { name: 'Matikan' }));
    expect(onAction).toHaveBeenCalledWith('whisper', 'stop');
    // Klik tidak mengubah label sebelum backend membuktikan proses mati.
    expect(whisperRow.textContent).toContain('Siap');
    expect(whisperRow.querySelector('.chip')?.textContent).toBe('Siap');
    fireEvent.click(screen.getByRole('button', { name: 'Nyalakan' }));
    expect(onAction).toHaveBeenCalledWith('hymt3', 'start');
    expect(container.querySelector('[data-module-id="ollama"]')?.querySelector('button')).toBeNull();
    expect(container.querySelector('[data-module-id="application"]')?.querySelector('button')).toBeNull();
  });

  it('konfirmasi pekerjaan aktif, log, status gagal/bentrok, dan supervisor tidak aktif', () => {
    const onConfirm = vi.fn();
    const onCancelConfirm = vi.fn();
    const onToggleLogs = vi.fn();
    const modules = modulesData([
      moduleStatus({ state: 'failed', ready: false, pid: null, can_start: true, can_stop: false, can_restart: false, reason: 'Proses berhenti sendiri.' }),
      moduleStatus({ id: 'cloud', name: 'GenVora-Cloud — TeraBox', state: 'conflict', ready: false, pid: null, can_start: false, can_stop: false, can_restart: false, reason: 'Port dipakai proses lain.' }),
    ], false);
    render(
      <ProvidersView
        {...base}
        modules={moduleProps(modules, {
          onConfirm,
          onCancelConfirm,
          onToggleLogs,
          confirmation: { id: 'whisper', action: 'stop', message: 'Matikan Whisper sekarang? Ada 1 pekerjaan aktif.' },
          logs: { id: 'whisper', lines: ['baris log <disensor>'], error: null, loading: false },
        })}
      />,
    );
    expect(screen.getByText(/Supervisor tidak aktif/)).toBeTruthy();
    expect(screen.getByText('Gagal')).toBeTruthy();
    expect(screen.getByText('Port bentrok')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Coba lagi' })).toBeTruthy();
    expect(screen.getByText('baris log <disensor>')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Batal' }));
    expect(onCancelConfirm).toHaveBeenCalledTimes(1);
    expect(onConfirm).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Matikan tetap' }));
    expect(onConfirm).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole('button', { name: 'Tutup log' }));
    expect(onToggleLogs).toHaveBeenCalledWith('whisper');
  });

  it('riwayat kosong dan galat riwayat dikatakan apa adanya', () => {
    const { rerender } = render(<ProvidersView {...base} />);
    expect(screen.getByText('Belum ada percobaan tercatat.')).toBeTruthy();
    rerender(<ProvidersView {...base} history={null} historyError="Riwayat tidak dapat dimuat." />);
    expect(screen.getByRole('alert').textContent).toContain('Riwayat tidak dapat dimuat');
  });
});
