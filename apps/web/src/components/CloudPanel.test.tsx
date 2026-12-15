// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CloudStatus } from '../types';
import { CloudPanel } from './CloudPanel';

const cloudStatus = vi.fn();
const cloudResolve = vi.fn();
const cloudImport = vi.fn();
vi.mock('../services/api', () => ({
  api: {
    cloudStatus: () => cloudStatus(),
    cloudResolve: (...args: unknown[]) => cloudResolve(...args),
    cloudImport: (...args: unknown[]) => cloudImport(...args),
    cloudAuthStart: vi.fn(),
    cloudAuthPoll: vi.fn(),
    cloudLogout: vi.fn(),
  },
}));
vi.mock('../hooks/useJobs', () => ({ useJobs: () => ({ jobs: [], cancel: vi.fn(), retry: vi.fn() }) }));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const status = (o: Partial<CloudStatus> = {}): CloudStatus => ({
  configured: true,
  available: true,
  module: 'genvora-cloud',
  version: '0.1.0',
  protocol: 1,
  capabilities: { provider: 'terabox', display_name: 'TeraBox', auth: 'unavailable', resolve: false, metadata: false, stream: false, temp_download: false },
  auth: { state: 'unconfigured', expires_at: null, reason: 'Kredensial belum dikonfigurasi.' },
  reason: null,
  ...o,
});

describe('CloudPanel', () => {
  it('tidak tampil bila modul tidak dikonfigurasi', async () => {
    cloudStatus.mockResolvedValue(status({ configured: false, available: false, capabilities: null, auth: null }));
    const { container } = render(<CloudPanel />);
    await waitFor(() => expect(cloudStatus).toHaveBeenCalled());
    expect(container.textContent).toBe('');
  });

  it('tanpa kredensial statusnya jujur, tanpa form atau tombol login palsu', async () => {
    cloudStatus.mockResolvedValue(status());
    render(<CloudPanel />);
    expect(await screen.findByText(/akses resmi belum terkonfigurasi/)).toBeTruthy();
    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.queryByLabelText(/Tautan berbagi/)).toBeNull();
  });

  it('sudah login: resolve lalu impor hanya sesudah konfirmasi hak', async () => {
    cloudStatus.mockResolvedValue(
      status({
        capabilities: { provider: 'terabox', display_name: 'TeraBox', auth: 'device_code', resolve: true, metadata: true, stream: false, temp_download: true },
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
    render(<CloudPanel />);
    fireEvent.change(await screen.findByLabelText(/Tautan berbagi/), { target: { value: 'https://www.terabox.com/s/1KodeUji' } });
    fireEvent.change(screen.getByLabelText('Kode ekstraksi'), { target: { value: 'a1b2' } });
    fireEvent.click(screen.getByRole('button', { name: 'Periksa tautan' }));
    expect(await screen.findByText('video-uji.mp4')).toBeTruthy();
    const button = screen.getByRole('button', { name: 'Impor ke Pustaka' }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    fireEvent.click(screen.getByRole('checkbox'));
    fireEvent.click(button);
    await waitFor(() => expect(cloudImport).toHaveBeenCalledWith('item-uji-1234', true));
  });
});
