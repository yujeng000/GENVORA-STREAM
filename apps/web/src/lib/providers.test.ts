import { describe, expect, it } from 'vitest';
import {
  assessChain,
  chainDownReason,
  effectiveRefs,
  formatAttemptDuration,
  languagesLabel,
  mixedProvenanceNote,
  sameMockness,
  segmentProvenance,
  selectableVoices,
  sortedChain,
  voicesLabel,
} from './providers';
import type { TtsProviderInfo, TtsProviderStatus } from '../types';

const info = (o: Partial<TtsProviderInfo> = {}): TtsProviderInfo => ({ id: 'local', name: 'Worker lokal', kind: 'local', languages: [], voices: [], ...o });
const node = (priority: number, p: TtsProviderInfo = info(), available = true, reason: string | null = null): TtsProviderStatus => ({
  priority,
  role: priority === 1 ? 'primary' : 'fallback',
  available,
  reason,
  checked_at: 100,
  timeout_secs: 60,
  provider: p,
});
const second = info({ id: 'local2', name: 'Worker kedua' });

describe('rantai provider', () => {
  it('diurutkan menurut prioritas tanpa mengubah input', () => {
    const given = [node(2, second), node(1)];
    expect(sortedChain(given).map((n) => n.provider.id)).toEqual(['local', 'local2']);
    expect(given[0]?.priority).toBe(2);
  });

  it('utama sehat tidak menghasilkan catatan; cadangan sehat dijelaskan', () => {
    expect(assessChain([node(1), node(2, second)], () => true).note).toBeNull();
    const a = assessChain([node(1, info(), false, 'mati'), node(2, second)], () => true);
    expect(a.usable?.provider.id).toBe('local2');
    expect(a.note).toContain('tetap bisa dimulai');
    expect(assessChain([node(1, info(), false)], () => true).usable).toBeNull();
  });

  it('alasan mati menyebut semua provider hanya bila memang lebih dari satu', () => {
    expect(chainDownReason([node(1, info(), false, 'koneksi ditolak')], 'cadangan')).toBe('koneksi ditolak');
    expect(chainDownReason([node(1, info(), false)], 'cadangan')).toBe('cadangan');
    expect(chainDownReason([node(1, info(), false, 'mati'), node(2, second, false)], 'x')).toContain('Semua provider');
  });

  it('mock dan nyata tidak pernah dianggap sama, termasuk provenans lama tanpa kind', () => {
    expect(effectiveRefs([], 'hymt3')).toEqual([{ id: 'hymt3', name: 'hymt3', kind: null }]);
    expect(effectiveRefs(undefined, 'mock')[0]?.kind).toBe('mock');
    expect(sameMockness(effectiveRefs([], 'hymt3'), [{ id: 'nllb', name: 'NLLB', kind: 'local' }])).toBe(true);
    expect(sameMockness(effectiveRefs([], 'mock'), [{ id: 'nllb', name: 'NLLB', kind: 'local' }])).toBe(false);
    expect(sameMockness([{ id: 'local', name: 'L', kind: 'local' }], [{ id: 'mock', name: 'M', kind: 'mock' }])).toBe(false);
  });

  it('suara hanya ditawarkan bila daftar gabungannya benar-benar lengkap', () => {
    expect(selectableVoices([node(1, info({ voices: ['satu', 'dua'] })), node(2, info({ id: 'local2', voices: ['dua', 'tiga'] }))])).toEqual(['satu', 'dua', 'tiga']);
    // Satu worker tidak membatasi suaranya: dropdown akan tampak lengkap padahal tidak.
    expect(selectableVoices([node(1, info({ voices: ['satu'] })), node(2, second)])).toEqual([]);
    expect(selectableVoices([])).toEqual([]);
  });
});

describe('provenans dan label jujur', () => {
  it('hanya penghasil segmen yang dihitung; id asing tidak dibuang', () => {
    const refs = [
      { id: 'local', name: 'Worker lokal', kind: 'local' as const },
      { id: 'local2', name: 'Worker kedua', kind: 'local' as const },
    ];
    expect(segmentProvenance(['local', null, 'asing'], refs).map((p) => p.id)).toEqual(['local', 'asing']);
    expect(mixedProvenanceNote(segmentProvenance(['local', 'local'], refs))).toBeNull();
    expect(mixedProvenanceNote(segmentProvenance(['local', 'local2', 'local2'], refs))).toBe('Campuran provider: Worker lokal 1 segmen, Worker kedua 2 segmen.');
  });

  it('daftar kosong bukan semua bahasa, dan durasi percobaan terbaca', () => {
    expect(languagesLabel([])).toContain('bukan jaminan semua bahasa');
    expect(languagesLabel(['id', 'en'])).toBe('id, en');
    expect(voicesLabel([])).toBe('Tidak dibatasi aplikasi');
    expect([formatAttemptDuration(250), formatAttemptDuration(1500), formatAttemptDuration(-1)]).toEqual(['250 ms', '1,5 dtk', '—']);
  });
});
