import { describe, expect, it } from 'vitest';
import { activeWorkLabel, moduleChipStatus, modulePollMs, MODULE_STATE_LABEL } from './modules';
import type { ModuleStatus } from '../types';

const status = (o: Partial<ModuleStatus> = {}): ModuleStatus => ({
  id: 'whisper', name: 'Whisper', control: 'managed', state: 'ready', ready: true, endpoint: '127.0.0.1:8765',
  detail: 'detail', started_at: null, starting_for_secs: null, pid: 1,
  active_work: { running: 0, queued: 0, assisted_sessions: 0 },
  can_start: false, can_stop: true, can_restart: true, reason: null, ...o,
});

describe('modul', () => {
  it('label dan chip membedakan siap, transisi, gagal, eksternal, dan bentrok', () => {
    expect(MODULE_STATE_LABEL.starting).toBe('Menyalakan…');
    expect(MODULE_STATE_LABEL.stopping).toBe('Mematikan…');
    expect(moduleChipStatus(status())).toBe('succeeded');
    expect(moduleChipStatus(status({ state: 'starting', ready: false }))).toBe('running');
    expect(moduleChipStatus(status({ state: 'failed', ready: false }))).toBe('failed');
    expect(moduleChipStatus(status({ state: 'external' }))).toBe('succeeded');
    expect(moduleChipStatus(status({ state: 'external', ready: false }))).toBe('queued');
    expect(moduleChipStatus(status({ state: 'conflict', ready: false }))).toBe('failed');
  });

  it('polling lebih cepat saat transisi dan label pekerjaan aktif eksplisit', () => {
    expect(modulePollMs([status({ state: 'starting', ready: false })], false)).toBe(2000);
    expect(modulePollMs([status()], false)).toBe(5000);
    expect(modulePollMs([status()], true)).toBe(2000);
    expect(activeWorkLabel(status())).toBeNull();
    expect(activeWorkLabel(status({ active_work: { running: 1, queued: 2, assisted_sessions: 3 } }))).toContain('6 pekerjaan aktif');
  });
});
