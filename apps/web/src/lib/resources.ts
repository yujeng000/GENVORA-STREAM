import type { SystemResources } from '../types';
import { formatBytes } from './format';

/**
 * Penyajian monitoring resource (v0.14.0). Nilai null dari backend selalu
 * tampil "tidak tersedia" — tidak pernah diganti 0 atau angka contoh.
 */

export const UNAVAILABLE = 'tidak tersedia';

export function formatPercent(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return UNAVAILABLE;
  return `${value >= 100 ? Math.round(value) : value.toFixed(1).replace('.', ',')}%`;
}

/** Lebar bar 0–100; nilai null tidak menggambar bar sama sekali. */
export function barPercent(value: number | null | undefined): number | null {
  if (value == null || !Number.isFinite(value)) return null;
  return Math.min(100, Math.max(0, value));
}

export function formatRate(bytesPerSec: number | null | undefined): string {
  if (bytesPerSec == null || !Number.isFinite(bytesPerSec) || bytesPerSec < 0) return UNAVAILABLE;
  return `${formatBytes(bytesPerSec)}/dtk`;
}

export function formatTemperature(celsius: number | null | undefined): string {
  if (celsius == null || !Number.isFinite(celsius)) return UNAVAILABLE;
  return `${celsius.toFixed(0)} °C`;
}

export interface ResourceMetric {
  id: string;
  label: string;
  value: string;
  detail: string;
  /** Persen bar; null = tanpa bar (data tidak tersedia). */
  bar: number | null;
}

export function resourceMetrics(r: SystemResources): ResourceMetric[] {
  const mem = r.memory;
  const disk = r.disk;
  const gpu = r.gpu;
  return [
    {
      id: 'cpu',
      label: 'CPU',
      value: formatPercent(r.cpu.percent),
      detail: r.cpu.logical_cores ? `${r.cpu.logical_cores} inti logis` : UNAVAILABLE,
      bar: barPercent(r.cpu.percent),
    },
    {
      id: 'ram',
      label: 'RAM',
      value: formatPercent(mem.percent),
      detail:
        mem.used_bytes != null && mem.total_bytes != null
          ? `${formatBytes(mem.used_bytes)} dari ${formatBytes(mem.total_bytes)}`
          : UNAVAILABLE,
      bar: barPercent(mem.percent),
    },
    {
      id: 'gpu',
      label: 'GPU',
      value: formatPercent(gpu.percent),
      detail:
        gpu.percent == null
          ? UNAVAILABLE
          : [
              gpu.temperature_c != null ? formatTemperature(gpu.temperature_c) : null,
              gpu.vram_used_bytes != null && gpu.vram_total_bytes != null
                ? `VRAM ${formatBytes(gpu.vram_used_bytes)} dari ${formatBytes(gpu.vram_total_bytes)}`
                : null,
            ]
              .filter(Boolean)
              .join(' · ') || 'terbaca dari sysfs',
      bar: barPercent(gpu.percent),
    },
    {
      id: 'disk',
      label: 'Disk storage',
      value: formatPercent(disk.percent),
      detail:
        disk.available_bytes != null && disk.total_bytes != null
          ? `bebas ${formatBytes(disk.available_bytes)} dari ${formatBytes(disk.total_bytes)}`
          : UNAVAILABLE,
      bar: barPercent(disk.percent),
    },
    {
      id: 'network',
      label: 'Jaringan',
      value: r.network.rx_bytes_per_sec == null && r.network.tx_bytes_per_sec == null ? UNAVAILABLE : `↓ ${formatRate(r.network.rx_bytes_per_sec)}`,
      detail: `↑ ${formatRate(r.network.tx_bytes_per_sec)}`,
      bar: null,
    },
  ];
}

/** Ringkasan resource satu modul untuk baris Provider; kosong bila tak ada data. */
export function moduleResourceLabel(r: SystemResources | null, moduleId: string): string | null {
  const row = r?.modules.find((m) => m.id === moduleId);
  if (!row || (row.cpu_percent == null && row.memory_bytes == null)) return null;
  const parts: string[] = [];
  if (row.cpu_percent != null) parts.push(`CPU ${formatPercent(row.cpu_percent)}`);
  if (row.memory_bytes != null) parts.push(`RAM ${formatBytes(row.memory_bytes)}`);
  return parts.join(' · ');
}
