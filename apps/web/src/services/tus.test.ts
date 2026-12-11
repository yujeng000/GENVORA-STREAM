import { describe, expect, it } from 'vitest';
import { backoffMs, chunkEnd, encodeMetadata, fingerprint } from './tus';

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

  it('fingerprint membedakan file berbeda', () => {
    const a = { name: 'a.mp4', size: 1, lastModified: 5 } as File;
    expect(fingerprint(a)).toBe(fingerprint({ ...a } as File));
    expect(fingerprint(a)).not.toBe(fingerprint({ ...a, size: 2 } as File));
  });
});
