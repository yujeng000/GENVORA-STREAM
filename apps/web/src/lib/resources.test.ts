import { describe, expect, it } from 'vitest';
import type { SystemResources } from '../types';
import { barPercent, formatPercent, formatRate, moduleResourceLabel, resourceMetrics, UNAVAILABLE } from './resources';

const kosong: SystemResources = {
  sampled_at: 1,
  sample_interval_ms: null,
  cpu: { percent: null, logical_cores: null },
  memory: { total_bytes: null, used_bytes: null, available_bytes: null, percent: null },
  gpu: { percent: null, temperature_c: null, vram_used_bytes: null, vram_total_bytes: null },
  disk: { total_bytes: null, used_bytes: null, available_bytes: null, percent: null },
  network: { rx_bytes_per_sec: null, tx_bytes_per_sec: null },
  modules: [{ id: 'whisper', pid: null, cpu_percent: null, memory_bytes: null }],
};

describe('monitoring resource jujur', () => {
  it('null tampil tidak tersedia, bukan 0%', () => {
    expect(formatPercent(null)).toBe(UNAVAILABLE);
    expect(formatRate(null)).toBe(UNAVAILABLE);
    expect(barPercent(null)).toBeNull();
    for (const metric of resourceMetrics(kosong)) {
      expect(metric.value).toBe(UNAVAILABLE);
      expect(metric.bar).toBeNull();
    }
  });

  it('nilai nyata diformat dan bar dibatasi 0-100', () => {
    const r: SystemResources = {
      ...kosong,
      sample_interval_ms: 3000,
      cpu: { percent: 42.34, logical_cores: 16 },
      memory: { total_bytes: 12 * 1024 ** 3, used_bytes: 6 * 1024 ** 3, available_bytes: 6 * 1024 ** 3, percent: 50 },
      gpu: { percent: 7, temperature_c: 48.4, vram_used_bytes: 512 * 1024 ** 2, vram_total_bytes: 2 * 1024 ** 3 },
      disk: { total_bytes: 500 * 1024 ** 3, used_bytes: 100 * 1024 ** 3, available_bytes: 400 * 1024 ** 3, percent: 20 },
      network: { rx_bytes_per_sec: 2048, tx_bytes_per_sec: 1024 },
      modules: [{ id: 'whisper', pid: 123, cpu_percent: 150, memory_bytes: 300 * 1024 ** 2 }],
    };
    const metrics = resourceMetrics(r);
    expect(metrics.find((m) => m.id === 'cpu')?.value).toBe('42,3%');
    expect(metrics.find((m) => m.id === 'cpu')?.detail).toBe('16 inti logis');
    expect(metrics.find((m) => m.id === 'gpu')?.detail).toContain('48 °C');
    expect(metrics.find((m) => m.id === 'network')?.value).toContain('/dtk');
    expect(barPercent(150)).toBe(100);
    expect(formatRate(410.8282582932722)).toBe('411 B/dtk');
    expect(moduleResourceLabel(r, 'whisper')).toContain('CPU 150%');
    expect(moduleResourceLabel(kosong, 'whisper')).toBeNull();
    expect(moduleResourceLabel(r, 'cloud')).toBeNull();
  });
});
