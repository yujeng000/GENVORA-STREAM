// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import type { MediaRecord, SystemResources } from '../types';
import { MediaThumb } from './MediaThumb';
import { ResourcePanel } from './ResourcePanel';

afterEach(cleanup);

const kosong: SystemResources = {
  sampled_at: 1,
  sample_interval_ms: null,
  cpu: { percent: null, logical_cores: 16 },
  memory: { total_bytes: 12 * 1024 ** 3, used_bytes: null, available_bytes: null, percent: null },
  gpu: { percent: null, temperature_c: null, vram_used_bytes: null, vram_total_bytes: null },
  disk: { total_bytes: null, used_bytes: null, available_bytes: null, percent: null },
  network: { rx_bytes_per_sec: null, tx_bytes_per_sec: null },
  modules: [],
};

describe('panel monitoring resource', () => {
  it('metrik tidak terbaca tampil tidak tersedia tanpa bar, bukan 0%', () => {
    const { container } = render(<ResourcePanel resources={kosong} />);
    expect(screen.getByText('Monitoring Resource')).toBeTruthy();
    expect(screen.getAllByText('tidak tersedia').length).toBeGreaterThanOrEqual(5);
    expect(container.textContent).not.toContain('0%');
    expect(container.querySelectorAll('[role="progressbar"]')).toHaveLength(0);
    expect(screen.getByText('16 inti logis')).toBeTruthy();
  });

  it('metrik nyata tampil dengan bar berlabel', () => {
    const r: SystemResources = {
      ...kosong,
      sample_interval_ms: 3000,
      cpu: { percent: 25, logical_cores: 16 },
      memory: { total_bytes: 12 * 1024 ** 3, used_bytes: 6 * 1024 ** 3, available_bytes: 6 * 1024 ** 3, percent: 50 },
      network: { rx_bytes_per_sec: 2048, tx_bytes_per_sec: 1024 },
    };
    render(<ResourcePanel resources={r} />);
    expect(screen.getByRole('progressbar', { name: /CPU 25,0%/ })).toBeTruthy();
    expect(screen.getByText(/dari 12/)).toBeTruthy();
  });
});

describe('thumbnail frame asli', () => {
  const rec = {
    id: 'abc',
    info: { duration_secs: 65, video: { width: 1280, height: 720 } },
  } as MediaRecord;

  it('memuat frame dari endpoint thumbnail dan fallback jujur saat gagal', () => {
    const { container } = render(<MediaThumb rec={rec} />);
    const img = container.querySelector('img');
    expect(img?.getAttribute('src')).toBe('/api/media/abc/thumbnail');
    expect(container.querySelector('[data-thumb="frame"]')).toBeTruthy();
    fireEvent.error(img!);
    expect(container.querySelector('img')).toBeNull();
    expect(container.querySelector('[data-thumb="fallback"]')).toBeTruthy();
    expect(screen.getByText('1280×720')).toBeTruthy();
    expect(screen.getByText('1:05')).toBeTruthy();
  });
});
