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
  sortedChain,
} from './providers';
import type { TranslationProviderInfo, TranslationProviderStatus } from '../types';

const info = (o: Partial<TranslationProviderInfo> = {}): TranslationProviderInfo => ({ id: 'hymt3', name: 'Hy-MT3', kind: 'local', supports_auto_detect: false, max_batch_items: 1, max_batch_chars: 2000, languages: [], ...o });
const node = (priority: number, p: TranslationProviderInfo = info(), available = true, reason: string | null = null): TranslationProviderStatus => ({
  priority,
  role: priority === 1 ? 'primary' : 'fallback',
  available,
  reason,
  checked_at: 100,
  timeout_secs: 60,
  provider: p,
});
const second = info({ id: 'nllb', name: 'NLLB' });

describe('rantai provider', () => {
  it('diurutkan menurut prioritas tanpa mengubah input', () => {
    const given = [node(2, second), node(1)];
    expect(sortedChain(given).map((n) => n.provider.id)).toEqual(['hymt3', 'nllb']);
    expect(given[0]?.priority).toBe(2);
  });

  it('utama sehat tidak menghasilkan catatan; cadangan sehat dijelaskan', () => {
    expect(assessChain([node(1), node(2, second)], () => true).note).toBeNull();
    const a = assessChain([node(1, info(), false, 'mati'), node(2, second)], () => true);
    expect(a.usable?.provider.id).toBe('nllb');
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
    expect(sameMockness([{ id: 'hymt3', name: 'H', kind: 'local' }], [{ id: 'mock', name: 'M', kind: 'mock' }])).toBe(false);
  });
});

describe('provenans dan label jujur', () => {
  it('hanya penghasil segmen yang dihitung; id asing tidak dibuang', () => {
    const refs = [
      { id: 'hymt3', name: 'Hy-MT3', kind: 'local' as const },
      { id: 'nllb', name: 'NLLB', kind: 'local' as const },
    ];
    expect(segmentProvenance(['hymt3', null, 'asing'], refs).map((p) => p.id)).toEqual(['hymt3', 'asing']);
    expect(mixedProvenanceNote(segmentProvenance(['hymt3', 'hymt3'], refs))).toBeNull();
    expect(mixedProvenanceNote(segmentProvenance(['hymt3', 'nllb', 'nllb'], refs))).toBe('Campuran provider: Hy-MT3 1 segmen, NLLB 2 segmen.');
  });

  it('daftar kosong bukan semua bahasa, dan durasi percobaan terbaca', () => {
    expect(languagesLabel([])).toContain('bukan jaminan semua bahasa');
    expect(languagesLabel(['id', 'en'])).toBe('id, en');
    expect([formatAttemptDuration(250), formatAttemptDuration(1500), formatAttemptDuration(-1)]).toEqual(['250 ms', '1,5 dtk', '—']);
  });
});
