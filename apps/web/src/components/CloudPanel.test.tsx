// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { CloudAssistedSession, CloudStatus, Job } from '../types';
import { CloudPanel } from './CloudPanel';

const cloudStatus = vi.fn();
const cloudResolve = vi.fn();
const cloudImport = vi.fn();
const assistedStart = vi.fn();
const assistedSession = vi.fn();
const assistedCancel = vi.fn();
const assistedImport = vi.fn();
const health = vi.fn();
const translationStatus = vi.fn();
let optionsState: { options: { target_language: string; translation_enabled: boolean }; loaded: boolean };
vi.mock('../services/api', () => ({
  api: {
    cloudStatus: () => cloudStatus(),
    cloudResolve: (...args: unknown[]) => cloudResolve(...args),
    cloudImport: (...args: unknown[]) => cloudImport(...args),
    cloudAssistedStart: (...args: unknown[]) => assistedStart(...args),
    cloudAssistedSession: (...args: unknown[]) => assistedSession(...args),
    cloudAssistedCancel: (...args: unknown[]) => assistedCancel(...args),
    cloudAssistedImport: (...args: unknown[]) => assistedImport(...args),
    health: () => health(),
    translationStatus: () => translationStatus(),
    cloudAuthStart: vi.fn(),
    cloudAuthPoll: vi.fn(),
    cloudLogout: vi.fn(),
  },
}));
vi.mock('../hooks/useJobs', () => ({ useJobs: () => ({ jobs: [], cancel: vi.fn(), retry: vi.fn() }) }));
vi.mock('../hooks/useOptions', () => ({ useOptions: () => optionsState }));

beforeEach(() => {
  optionsState = { options: { target_language: 'en', translation_enabled: true }, loaded: true };
  health.mockResolvedValue({ features: { transcription: { configured: false, available: false, engine: null, model: null, reason: 'Mesin mati.' } } });
  translationStatus.mockResolvedValue({ configured: false, available: false, provider: null, providers: [], retries: 0, reason: 'Provider mati.' });
});
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const caps = (o: object = {}) => ({
  provider: 'terabox',
  display_name: 'TeraBox',
  auth: 'unavailable' as const,
  resolve: false,
  metadata: false,
  stream: false,
  temp_download: false,
  assisted_download: false,
  downloads_dir: null,
  assisted_reason: null,
  ...o,
});
const status = (o: Partial<CloudStatus> = {}): CloudStatus => ({
  configured: true,
  available: true,
  module: 'genvora-cloud',
  version: '1.0.0',
  protocol: 1,
  capabilities: caps(),
  auth: { state: 'unconfigured', expires_at: null, reason: 'Kredensial belum dikonfigurasi.' },
  reason: null,
  ...o,
});
const assistedStatus = (o: Partial<CloudStatus> = {}) => status({ capabilities: caps({ assisted_download: true, downloads_dir: '/home/uji/Downloads' }), ...o });
const session = (o: Partial<CloudAssistedSession> = {}): CloudAssistedSession => ({
  session_id: 'sesi-1',
  state: 'waiting',
  open_url: null,
  downloads_dir: '/home/uji/Downloads',
  expires_at: 1800000000,
  in_progress: 0,
  candidates: [],
  message: null,
  ...o,
});
const candidate = (id: string, name: string) => ({ candidate_id: id, name, size_bytes: 2048, duration_secs: 42.5, width: 1280, height: 720 });
const job = (o: Partial<Job> = {}): Job => ({
  id: 'job-1',
  kind: 'import_cloud',
  media_id: null,
  status: 'queued',
  progress: 0,
  error: null,
  params: null,
  attempts: 0,
  created_at: 1,
  updated_at: 1,
  ...o,
});
const tampil = () =>
  render(
    <MemoryRouter>
      <CloudPanel />
    </MemoryRouter>,
  );

async function mulaiAssisted(auto = false) {
  fireEvent.change(await screen.findByLabelText(/untuk unduh terbantu/), { target: { value: 'https://www.terabox.com/s/1KodeUji' } });
  if (auto) fireEvent.click(screen.getByLabelText(/Transkrip dan terjemahkan otomatis/));
  fireEvent.click(screen.getByLabelText(/Saya berhak mengunduh/));
  fireEvent.click(screen.getByRole('button', { name: 'Mulai unduh terbantu' }));
}

describe('CloudPanel', () => {
  it('tidak tampil bila modul tidak dikonfigurasi', async () => {
    cloudStatus.mockResolvedValue(status({ configured: false, available: false, capabilities: null, auth: null }));
    const { container } = tampil();
    await waitFor(() => expect(cloudStatus).toHaveBeenCalled());
    expect(container.textContent).toBe('');
  });

  it('tanpa kredensial dan tanpa assisted statusnya jujur, tanpa form atau tombol login palsu', async () => {
    cloudStatus.mockResolvedValue(status({ capabilities: caps({ assisted_reason: 'Folder unduhan tidak ada.' }) }));
    tampil();
    expect(await screen.findByText(/Open Platform belum terkonfigurasi/)).toBeTruthy();
    expect(screen.getByText(/Unduh terbantu tidak tersedia: Folder unduhan tidak ada/)).toBeTruthy();
    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.queryByLabelText(/Tautan/)).toBeNull();
  });

  it('sudah login: resolve lalu impor Open Platform hanya sesudah konfirmasi hak', async () => {
    cloudStatus.mockResolvedValue(
      status({
        capabilities: caps({ auth: 'device_code', resolve: true, metadata: true, temp_download: true }),
        auth: { state: 'signed_in', expires_at: 1800000000, reason: null },
      }),
    );
    cloudResolve.mockResolvedValue({
      item_id: 'item-uji-1234',
      provider: 'terabox',
      metadata: { title: 'video-uji.mp4', size_bytes: 2048, duration_secs: 42, width: 1280, height: 720, media_kind: 'video' },
      can_stream: false,
      can_download: true,
      expires_at: 1800000000,
    });
    cloudImport.mockResolvedValue({ id: 'job-1' });
    tampil();
    fireEvent.change(await screen.findByLabelText(/Tautan berbagi TeraBox \(Open Platform\)/), { target: { value: 'https://www.terabox.com/s/1KodeUji' } });
    fireEvent.change(screen.getByLabelText('Kode ekstraksi'), { target: { value: 'a1b2' } });
    fireEvent.click(screen.getByRole('button', { name: 'Periksa tautan' }));
    expect(await screen.findByText('video-uji.mp4')).toBeTruthy();
    const button = screen.getByRole('button', { name: 'Impor ke Pustaka' }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    fireEvent.click(screen.getByRole('checkbox'));
    fireEvent.click(button);
    await waitFor(() => expect(cloudImport).toHaveBeenCalledWith('item-uji-1234', true));
  });

  it('assisted jalan walau Open Platform belum terkonfigurasi dan engine mati; satu berkas diimpor otomatis sekali', async () => {
    cloudStatus.mockResolvedValue(assistedStatus());
    assistedStart.mockResolvedValue(session({ open_url: 'https://www.terabox.com/s/1KodeUji' }));
    assistedSession
      .mockResolvedValueOnce(session({ state: 'downloading', in_progress: 1 }))
      .mockResolvedValue(session({ state: 'ready', candidates: [candidate('kand-1', 'film.mp4')] }));
    assistedImport.mockResolvedValue(job({ status: 'succeeded', progress: 1, media_id: 'media-1' }));
    const { container } = tampil();

    const url = (await screen.findByLabelText(/untuk unduh terbantu/)) as HTMLInputElement;
    expect(screen.getByText(/Open Platform belum terkonfigurasi/)).toBeTruthy();
    expect(screen.getByText(/domain berbagi yang dikenali juga diterima dan akan dibuka di situs resmi/)).toBeTruthy();
    expect(await screen.findByText(/mesin transkripsi tidak tersedia: Mesin mati/)).toBeTruthy();
    expect(screen.getByText(/provider terjemahan tidak tersedia: Provider mati/)).toBeTruthy();
    expect(screen.getByText(/Impor ke Pustaka tetap bisa/)).toBeTruthy();
    expect((screen.getByLabelText('Bahasa tujuan') as HTMLSelectElement).value).toBe('en'); // global sesudah loaded
    expect((screen.getByLabelText(/Transkrip dan terjemahkan otomatis/) as HTMLInputElement).checked).toBe(false);
    // Pernyataan hak reset saat tautan berubah.
    fireEvent.change(url, { target: { value: 'https://www.terabox.com/s/1Lain' } });
    fireEvent.click(screen.getByLabelText(/Saya berhak mengunduh/));
    fireEvent.change(url, { target: { value: 'https://www.terabox.com/s/1KodeUji' } });
    expect((screen.getByLabelText(/Saya berhak mengunduh/) as HTMLInputElement).checked).toBe(false);
    expect((screen.getByRole('button', { name: 'Mulai unduh terbantu' }) as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByLabelText(/Transkrip dan terjemahkan otomatis/));
    fireEvent.click(screen.getByLabelText(/Saya berhak mengunduh/));
    fireEvent.click(screen.getByRole('button', { name: 'Mulai unduh terbantu' }));
    const anchor = (await screen.findByRole('link', { name: /Buka TeraBox resmi/ })) as HTMLAnchorElement;
    expect(assistedStart).toHaveBeenCalledWith('https://www.terabox.com/s/1KodeUji', true);
    expect(anchor.href).toBe('https://www.terabox.com/s/1KodeUji');
    expect(anchor.target).toBe('_blank');
    expect(anchor.rel).toContain('noopener');
    expect(anchor.rel).toContain('noreferrer');
    expect(container.textContent).not.toContain('%'); // menunggu/unduhan browser tanpa persen karangan

    expect(await screen.findByText(/Unduhan browser terlihat/, undefined, { timeout: 3000 })).toBeTruthy();
    expect(container.textContent).not.toContain('%');
    expect(await screen.findByRole('link', { name: 'Buka video' }, { timeout: 3000 })).toBeTruthy();
    expect(assistedImport).toHaveBeenCalledTimes(1);
    expect(assistedImport).toHaveBeenCalledWith('sesi-1', 'kand-1', true, 'en', true);
    expect(screen.queryByRole('button', { name: /Coba lagi|Ulangi/ })).toBeNull(); // tanpa retry sesi
    // GET sesi sekali sesudah sukses; di sini belum completed, jadi status
    // berkas sumber dinyatakan tidak diketahui, bukan diklaim sudah dihapus.
    expect(await screen.findByText(/Status berkas di folder unduhan tidak diketahui/)).toBeTruthy();
    expect(container.textContent).not.toContain('salinan di folder unduhan sudah dihapus');
    expect(container.textContent).not.toContain('sudah tidak ada');
  });

  it('beberapa berkas: radio pilihan, yang terpilih saja yang diimpor', async () => {
    cloudStatus.mockResolvedValue(assistedStatus());
    assistedStart.mockResolvedValue(session({ open_url: 'https://www.terabox.com/s/1KodeUji' }));
    assistedSession.mockResolvedValue(session({ state: 'choice_required', candidates: [candidate('kand-1', 'satu.mp4'), candidate('kand-2', 'dua.mkv')] }));
    assistedImport.mockResolvedValue(job());
    tampil();
    await mulaiAssisted();
    expect(await screen.findByText(/Beberapa video baru/, undefined, { timeout: 3000 })).toBeTruthy();
    const button = screen.getByRole('button', { name: 'Impor berkas terpilih' }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    fireEvent.click(screen.getByLabelText(/dua\.mkv/));
    fireEvent.click(button);
    await waitFor(() => expect(assistedImport).toHaveBeenCalledWith('sesi-1', 'kand-2', true, 'en', false));
    expect(assistedImport).toHaveBeenCalledTimes(1);
  });

  it('pemantauan bisa dibatalkan, dan kedua alur tampil bersama saat sudah login', async () => {
    cloudStatus.mockResolvedValue(
      assistedStatus({
        capabilities: caps({ auth: 'device_code', resolve: true, metadata: true, temp_download: true, assisted_download: true, downloads_dir: '/home/uji/Downloads' }),
        auth: { state: 'signed_in', expires_at: 1800000000, reason: null },
      }),
    );
    assistedStart.mockResolvedValue(session({ open_url: 'https://www.terabox.com/s/1KodeUji' }));
    assistedCancel.mockResolvedValue(session({ state: 'cancelled' }));
    const { container } = tampil();
    await screen.findByLabelText(/untuk unduh terbantu/);
    expect(screen.getByLabelText(/Tautan berbagi TeraBox \(Open Platform\)/)).toBeTruthy();
    expect(container.querySelector('#cloud-assisted-url')).toBeTruthy();
    expect(container.querySelector('#cloud-url')).toBeTruthy();
    await mulaiAssisted();
    fireEvent.click(await screen.findByRole('button', { name: 'Batalkan pemantauan' }));
    expect(await screen.findByText(/Pemantauan dibatalkan/)).toBeTruthy();
    expect(assistedCancel).toHaveBeenCalledWith('sesi-1');
    expect(assistedImport).not.toHaveBeenCalled();
  });

  it('modul dimulai ulang dan sesi hilang: reset lokal upaya terbaik, tidak macet', async () => {
    cloudStatus.mockResolvedValue(assistedStatus());
    assistedStart.mockResolvedValue(session({ open_url: 'https://www.terabox.com/s/1KodeUji' }));
    const hilang = new Error('Sesi unduhan terbantu tidak dikenal atau modul pernah dimulai ulang. Mulai lagi dari tautannya.');
    assistedSession.mockRejectedValue(hilang);
    assistedCancel.mockRejectedValue(hilang);
    tampil();
    await mulaiAssisted();
    expect(await screen.findByText(/modul pernah dimulai ulang/, undefined, { timeout: 3000 })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Mulai sesi baru' }));
    // Cancel dicoba tetapi gagal; form tetap kembali, bukan terkunci di sesi hilang.
    expect(await screen.findByLabelText(/untuk unduh terbantu/)).toBeTruthy();
    expect(assistedCancel).toHaveBeenCalledWith('sesi-1');
  });

  it('job sukses tetapi sumber berubah: message modul ditampilkan, tanpa klaim dihapus', async () => {
    cloudStatus.mockResolvedValue(assistedStatus());
    assistedStart.mockResolvedValue(session({ open_url: 'https://www.terabox.com/s/1KodeUji' }));
    assistedSession
      .mockResolvedValueOnce(session({ state: 'ready', candidates: [candidate('kand-1', 'film.mp4')] }))
      .mockResolvedValueOnce(
        session({ state: 'completed', message: 'Video sudah masuk Pustaka, tetapi berkas di folder unduhan berubah sejak diimpor jadi tidak dihapus.' }),
      );
    assistedImport.mockResolvedValue(job({ status: 'succeeded', progress: 1, media_id: 'media-1' }));
    const { container } = tampil();
    await mulaiAssisted();
    expect(await screen.findByText(/berubah sejak diimpor jadi tidak dihapus/, undefined, { timeout: 3000 })).toBeTruthy();
    expect(container.textContent).not.toContain('sudah tidak ada');
    expect(assistedSession).toHaveBeenCalledTimes(2); // satu polling + tepat satu GET sesudah sukses
  });

  it('job sukses tetapi sesi akhir tidak dapat dimuat: status sumber tidak diketahui', async () => {
    cloudStatus.mockResolvedValue(assistedStatus());
    assistedStart.mockResolvedValue(session({ open_url: 'https://www.terabox.com/s/1KodeUji' }));
    assistedSession
      .mockResolvedValueOnce(session({ state: 'ready', candidates: [candidate('kand-1', 'film.mp4')] }))
      .mockRejectedValueOnce(new Error('Modul cloud tidak berjalan.'));
    assistedImport.mockResolvedValue(job({ status: 'succeeded', progress: 1, media_id: 'media-1' }));
    const { container } = tampil();
    await mulaiAssisted();
    expect(await screen.findByText(/Status berkas di folder unduhan tidak diketahui/, undefined, { timeout: 3000 })).toBeTruthy();
    expect(screen.getByRole('link', { name: 'Buka video' })).toBeTruthy();
    expect(container.textContent).not.toContain('sudah tidak ada');
    expect(assistedSession).toHaveBeenCalledTimes(2);
  });

  it('POST impor gagal sebelum job: bisa dicoba lagi manual dengan sesi/kandidat yang sama', async () => {
    cloudStatus.mockResolvedValue(assistedStatus());
    assistedStart.mockResolvedValue(session({ open_url: 'https://www.terabox.com/s/1KodeUji' }));
    assistedSession
      .mockResolvedValueOnce(session({ state: 'ready', candidates: [candidate('kand-1', 'film.mp4')] }))
      .mockResolvedValueOnce(session({ state: 'completed' }));
    assistedImport
      .mockRejectedValueOnce(new Error('Modul cloud tidak merespons.'))
      .mockResolvedValueOnce(job({ status: 'succeeded', progress: 1, media_id: 'media-1' }));
    tampil();
    await mulaiAssisted(true);
    expect(await screen.findByText('Modul cloud tidak merespons.', undefined, { timeout: 3000 })).toBeTruthy();
    expect(assistedImport).toHaveBeenCalledTimes(1); // tidak berputar sendiri
    fireEvent.click(screen.getByRole('button', { name: 'Coba lagi impor berkas yang sama' }));
    expect(await screen.findByRole('link', { name: 'Buka video' })).toBeTruthy();
    expect(assistedImport).toHaveBeenCalledTimes(2);
    expect(assistedImport).toHaveBeenNthCalledWith(1, 'sesi-1', 'kand-1', true, 'en', true);
    expect(assistedImport).toHaveBeenNthCalledWith(2, 'sesi-1', 'kand-1', true, 'en', true);
    // Hanya sesi completed tanpa message yang boleh menyatakan salinannya hilang.
    expect(await screen.findByText('Salinan di folder unduhan sudah tidak ada.')).toBeTruthy();
  });

  it('terjemahan global mati dinyatakan: terjemahan otomatis dilewati', async () => {
    optionsState = { options: { target_language: 'en', translation_enabled: false }, loaded: true };
    cloudStatus.mockResolvedValue(assistedStatus());
    tampil();
    await screen.findByLabelText(/untuk unduh terbantu/);
    expect(screen.getByText(/Terjemahan global sedang mati, jadi terjemahan otomatis dilewati/)).toBeTruthy();
  });
});
