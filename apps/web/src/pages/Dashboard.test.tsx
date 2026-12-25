// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router-dom';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { DashboardStats, Job, MediaRecord } from '../types';

const state = vi.hoisted(() => ({
  jobs: [] as Job[],
  media: [] as MediaRecord[],
  stats: null as DashboardStats | null,
}));

vi.mock('../hooks/useJobs', () => ({
  useJobs: () => ({ jobs: state.jobs, live: true, cancel: vi.fn(), retry: vi.fn(), remove: vi.fn() }),
}));
vi.mock('../services/api', () => ({
  api: {
    listMedia: vi.fn(async () => state.media),
    dashboardStats: vi.fn(async () => state.stats),
    modules: vi.fn(async () => ({
      modules: [
        { id: 'whisper', ready: true, state: 'ready' },
        { id: 'hymt3', ready: false, state: 'stopped' },
        { id: 'cloud', ready: false, state: 'not_configured' },
        { id: 'tools', ready: false, state: 'status_only' },
      ],
    })),
    systemResources: vi.fn(async () => ({
      sampled_at: 1,
      sample_interval_ms: null,
      cpu: { percent: null, logical_cores: 16 },
      memory: { total_bytes: null, used_bytes: null, available_bytes: null, percent: null },
      gpu: { percent: null, temperature_c: null, vram_used_bytes: null, vram_total_bytes: null },
      disk: { total_bytes: null, used_bytes: null, available_bytes: null, percent: null },
      network: { rx_bytes_per_sec: null, tx_bytes_per_sec: null },
      modules: [],
    })),
  },
}));

import { Dashboard } from './Dashboard';

const media = (o: Partial<MediaRecord> = {}): MediaRecord => ({
  id: 'm1',
  display_name: 'Video Uji',
  size_bytes: 2048,
  created_at: 10,
  file_name: 'm1.mp4',
  info: { container: 'mp4', duration_secs: 90, bit_rate: null, video: { codec: 'h264', width: 1280, height: 720, fps: 30 }, audio: [] },
  browser_playable: true,
  playback_note: null,
  playback_file: null,
  source_url: null,
  transcript: null,
  overrides: null,
  translations: [],
  ...o,
});

afterEach(() => {
  cleanup();
  state.jobs = [];
  state.media = [];
  state.stats = null;
});

describe('Beranda padat rev3', () => {
  it('empat KPI, grafik, aktivitas langsung, dan panel bawah dari data nyata', async () => {
    const now = Math.floor(Date.now() / 1000);
    state.media = [media()];
    state.jobs = [
      { id: 'j1', kind: 'transcribe', media_id: 'm1', status: 'running', progress: 0.4, error: null, params: null, attempts: 1, created_at: now - 60, updated_at: now - 5 },
    ];
    state.stats = {
      generated_at: now,
      days: 30,
      totals: { queued: 0, running: 1, succeeded: 9, failed: 2, cancelled: 0, avg_completion_secs: 125 },
      by_kind: [
        { kind: 'transcribe', total: 6, succeeded: 5, failed: 1, active: 1, avg_completion_secs: 100 },
        { kind: 'translate', total: 3, succeeded: 3, failed: 0, active: 0, avg_completion_secs: 20 },
        { kind: 'import_url', total: 2, succeeded: 1, failed: 1, active: 0, avg_completion_secs: 300 },
        { kind: 'import_cloud', total: 0, succeeded: 0, failed: 0, active: 0, avg_completion_secs: null },
        { kind: 'prepare_playback', total: 1, succeeded: 1, failed: 0, active: 0, avg_completion_secs: 10 },
      ],
      daily: [],
    };
    const { container } = render(
      <MemoryRouter>
        <Dashboard />
      </MemoryRouter>,
    );
    await waitFor(() => expect(screen.getByText('9')).toBeTruthy());
    expect(container.querySelectorAll('.kpi-card')).toHaveLength(4);
    expect(container.querySelector('.orb-hero')).toBeNull();
    for (const teks of ['Total Video', 'Pekerjaan Selesai', 'Transkrip & Terjemahan', 'Rata-rata Selesai', 'Aktivitas Pemrosesan', 'Aktivitas Langsung', 'Alur Teratas', 'Mesin AI', 'Monitoring', 'Penyimpanan']) {
      expect(screen.getAllByText(teks).length, teks).toBeGreaterThan(0);
    }
    expect(screen.getAllByText(/Mentranskripsi 40%/)[0]).toBeTruthy();
    expect(screen.getAllByText('2,1 mnt')[0]).toBeTruthy();
    expect(screen.getByText(/sejak pekerjaan dibuat/)).toBeTruthy();
    // Monitoring tidak terbaca tampil jujur, bukan 0%.
    expect(screen.getAllByText('tidak tersedia').length).toBeGreaterThan(0);
    expect(container.textContent).not.toMatch(/token|akurasi|Rendering|Upgrade/i);
  });

  it('keadaan kosong jujur tanpa garis/angka contoh', async () => {
    state.stats = {
      generated_at: 1,
      days: 30,
      totals: { queued: 0, running: 0, succeeded: 0, failed: 0, cancelled: 0, avg_completion_secs: null },
      by_kind: [],
      daily: [],
    };
    render(
      <MemoryRouter>
        <Dashboard />
      </MemoryRouter>,
    );
    await waitFor(() => expect(screen.getByText(/Belum ada pekerjaan dalam 30 hari/)).toBeTruthy());
    expect(screen.getByText(/Belum ada pekerjaan\. Unggah atau impor/)).toBeTruthy();
    expect(screen.getAllByText('—').length).toBeGreaterThan(0);
  });
});
