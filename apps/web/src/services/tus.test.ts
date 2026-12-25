import { describe, expect, it } from 'vitest';
import { backoffMs, chunkEnd, encodeMetadata, fingerprint, isTusUploadUrl } from './tus';

describe('tus helpers', () => {
  it('metadata nama file di-encode base64 UTF-8', () => {
    expect(encodeMetadata('video.mp4')).toBe(`filename ${btoa('video.mp4')}`);
    const b64 = encodeMetadata('film é 日本.mp4').split(' ')[1];
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    expect(new TextDecoder().decode(bytes)).toBe('film é 日本.mp4');
  });

  it('potongan tidak melewati ukuran file', () => {
    expect(chunkEnd(0, 100, 30)).toBe(30);
    expect(chunkEnd(90, 100, 30)).toBe(100);
    expect(chunkEnd(100, 100, 30)).toBe(100);
  });

  it('backoff bertambah dan dibatasi 8 detik', () => {
    expect([0, 1, 2, 3].map(backoffMs)).toEqual([500, 1000, 2000, 4000]);
    expect(backoffMs(10)).toBe(8000);
  });

  it('hanya /api/tus/<uuid> yang diterima sebagai URL upload/resume', () => {
    expect(isTusUploadUrl('/api/tus/123e4567-e89b-42d3-a456-426614174000')).toBe(true);
    expect(isTusUploadUrl('/api/tus/123E4567-E89B-42D3-A456-426614174000')).toBe(true);
    for (const bad of [
      null,
      undefined,
      '',
      'https://evil.example/api/tus/123e4567-e89b-42d3-a456-426614174000',
      '//evil.example/api/tus/123e4567-e89b-42d3-a456-426614174000',
      '/api/tus/123e4567-e89b-42d3-a456-426614174000?x=1',
      '/api/tus/123e4567-e89b-42d3-a456-426614174000/',
      '/api/tus/../settings',
      '/api/tus/bukan-uuid',
      '/api/tus/123e4567-e89b-42d3-a456-42661417400',
      '/api/media/123e4567-e89b-42d3-a456-426614174000',
      'javascript:alert(1)',
    ]) {
      expect(isTusUploadUrl(bad), String(bad)).toBe(false);
    }
  });

  it('metadata niat potong dan fingerprint rentang berbeda', () => {
    const trim = { startMs: 600_000, endMs: 1_500_000, mode: 'trim_transcribe_translate' as const, targetLanguage: 'id' };
    const meta = encodeMetadata('film.mkv', trim);
    const decoded = Object.fromEntries(meta.split(',').map((pair) => { const [k, v] = pair.split(' '); return [k, atob(v)]; }));
    expect(decoded).toMatchObject({ filename: 'film.mkv', trim_start_ms: '600000', trim_end_ms: '1500000', trim_mode: 'trim_transcribe_translate', keep_original: 'false', target_language: 'id' });
    const a = { name: 'a.mp4', size: 1, lastModified: 5 } as File;
    expect(fingerprint(a, trim)).not.toBe(fingerprint(a, { ...trim, endMs: 1_200_000 }));
    expect(fingerprint(a, trim)).not.toBe(fingerprint(a));
  });

  it('fingerprint membedakan file berbeda', () => {
    const a = { name: 'a.mp4', size: 1, lastModified: 5 } as File;
    expect(fingerprint(a)).toBe(fingerprint({ ...a } as File));
    expect(fingerprint(a)).not.toBe(fingerprint({ ...a, size: 2 } as File));
  });
});
