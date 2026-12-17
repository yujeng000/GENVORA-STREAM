import type { ModuleStatus } from '../types';

export type ModuleAction = 'start' | 'stop' | 'restart';

export const MODULE_STATE_LABEL: Record<ModuleStatus['state'], string> = {
  ready: 'Siap',
  starting: 'Menyalakan…',
  stopping: 'Mematikan…',
  stopped: 'Mati',
  failed: 'Gagal',
  external: 'Jalan dari luar GenVora',
  conflict: 'Port bentrok',
  not_configured: 'Belum dikonfigurasi',
  not_installed: 'Belum terpasang/siap lokal',
  status_only: 'Hanya status',
};

export function moduleChipStatus(module: ModuleStatus): string {
  if (module.state === 'ready' || (module.state === 'external' && module.ready)) return 'succeeded';
  if (module.state === 'starting' || module.state === 'stopping') return 'running';
  if (module.state === 'failed' || module.state === 'conflict') return 'failed';
  if (module.state === 'external' || module.state === 'not_installed') return 'queued';
  return 'cancelled';
}

export function modulePollMs(modules: ModuleStatus[] | null, busy: boolean): number {
  if (busy || modules?.some((m) => m.state === 'starting' || m.state === 'stopping')) return 2_000;
  return 5_000;
}

export function activeWorkLabel(module: ModuleStatus): string | null {
  const work = module.active_work;
  const total = work.running + work.queued + work.assisted_sessions;
  if (total === 0) return null;
  return `${total} pekerjaan aktif (${work.running} berjalan, ${work.queued} antre, ${work.assisted_sessions} sesi terbantu)`;
}

export function startLabel(module: ModuleStatus): string {
  return module.state === 'failed' ? 'Coba lagi' : 'Nyalakan';
}
