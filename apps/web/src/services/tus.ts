import type { TrimMode } from '../types';
import { ApiError, notifyUnauthorized } from './api';

const TUS = { 'Tus-Resumable': '1.0.0' };
export const DEFAULT_CHUNK = 8 * 1024 * 1024;
const MAX_RETRIES = 5;

/** Niat potong unggahan (v0.15.0); simpan potongan saja selalu. */
export interface TusTrimIntent {
  startMs: number;
  endMs: number;
  mode: TrimMode;
  targetLanguage?: string | null;
}

export interface TusUploadResult {
  mediaId: string;
  trimJobId: string | null;
  trimError: boolean;
}

const b64 = (value: string): string => {
  const bytes = new TextEncoder().encode(value);
  let bin = '';
  bytes.forEach((b) => (bin += String.fromCharCode(b)));
  return btoa(bin);
};

/** Upload-Metadata: nilai base64 dari UTF-8 (mendukung nama file non-ASCII). */
export function encodeMetadata(filename: string, trim?: TusTrimIntent): string {
  const pairs: [string, string][] = [['filename', filename]];
  if (trim) {
    pairs.push(
      ['trim_start_ms', String(Math.round(trim.startMs))],
      ['trim_end_ms', String(Math.round(trim.endMs))],
      ['trim_mode', trim.mode],
      ['keep_original', 'false'],
    );
    if (trim.mode === 'trim_transcribe_translate' && trim.targetLanguage) pairs.push(['target_language', trim.targetLanguage]);
  }
  return pairs.map(([k, v]) => `${k} ${b64(v)}`).join(',');
}

/** Batas akhir (eksklusif) potongan berikutnya. */
export function chunkEnd(offset: number, total: number, chunk: number = DEFAULT_CHUNK): number {
  return Math.min(offset + chunk, total);
}

/** Jeda antar percobaan ulang: 0.5s, 1s, 2s, 4s, ... maksimal 8s. */
export function backoffMs(attempt: number): number {
  return Math.min(500 * 2 ** attempt, 8000);
}

/**
 * Satu-satunya bentuk URL upload yang diterbitkan backend: /api/tus/<uuid>.
 * Nilai resume dari localStorage dan header Location sama-sama divalidasi dengan ini,
 * agar nilai yang diubah/asing tidak membuat browser mengirim file (dengan kredensial)
 * ke alamat lain.
 */
const TUS_URL_RE = /^\/api\/tus\/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
export const isTusUploadUrl = (url: string | null | undefined): url is string => typeof url === 'string' && TUS_URL_RE.test(url);

export const fingerprint = (f: File, trim?: TusTrimIntent): string =>
  `gv-tus:${f.name}:${f.size}:${f.lastModified}` +
  (trim ? `:trim:${Math.round(trim.startMs)}:${Math.round(trim.endMs)}:${trim.mode}:${trim.targetLanguage ?? ''}` : '');

const storage = {
  get: (k: string) => {
    try {
      return localStorage.getItem(k);
    } catch {
      return null;
    }
  },
  set: (k: string, v: string) => {
    try {
      localStorage.setItem(k, v);
    } catch {
      /* mode privat: resume antar sesi tidak tersedia */
    }
  },
  del: (k: string) => {
    try {
      localStorage.removeItem(k);
    } catch {
      /* abaikan */
    }
  },
};

export interface TusOptions {
  onProgress: (loaded: number, total: number) => void;
  /** Dipanggil bila upload dilanjutkan dari offset > 0 (mis. setelah koneksi putus atau halaman dimuat ulang). */
  onResume?: (offset: number) => void;
  signal?: AbortSignal;
  chunkSize?: number;
  trim?: TusTrimIntent;
}

const sleep = (ms: number, signal?: AbortSignal) =>
  new Promise<void>((resolve, reject) => {
    const t = setTimeout(resolve, ms);
    signal?.addEventListener('abort', () => {
      clearTimeout(t);
      reject(new ApiError('Upload dibatalkan.', 0));
    });
  });

async function errorFrom(res: Response): Promise<ApiError> {
  let msg = `Upload gagal (${res.status})`;
  try {
    msg = (await res.json())?.error?.message ?? msg;
  } catch {
    /* bukan JSON */
  }
  return new ApiError(msg, res.status);
}

async function head(url: string, signal?: AbortSignal): Promise<Response> {
  return fetch(url, { method: 'HEAD', headers: TUS, credentials: 'same-origin', signal });
}

/** PATCH satu potongan lewat XHR (agar progres per-byte tersedia). */
function patchChunk(url: string, offset: number, blob: Blob, onBytes: (n: number) => void, signal?: AbortSignal) {
  return new Promise<{ status: number; offset: number; mediaId: string | null; trimJobId: string | null; trimError: boolean; body: string }>((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open('PATCH', url);
    xhr.withCredentials = true;
    xhr.setRequestHeader('Tus-Resumable', '1.0.0');
    xhr.setRequestHeader('Content-Type', 'application/offset+octet-stream');
    xhr.setRequestHeader('Upload-Offset', String(offset));
    xhr.upload.onprogress = (e) => e.lengthComputable && onBytes(e.loaded);
    xhr.onerror = () => reject(new TypeError('network'));
    xhr.onabort = () => reject(new ApiError('Upload dibatalkan.', 0));
    xhr.onload = () =>
      resolve({
        status: xhr.status,
        offset: Number(xhr.getResponseHeader('Upload-Offset') ?? NaN),
        mediaId: xhr.getResponseHeader('X-Genvora-Media-Id'),
        trimJobId: xhr.getResponseHeader('X-Genvora-Trim-Job-Id'),
        trimError: xhr.getResponseHeader('X-Genvora-Trim-Error') === '1',
        body: xhr.responseText,
      });
    signal?.addEventListener('abort', () => xhr.abort());
    xhr.send(blob);
  });
}

/**
 * Upload resumable. Mengembalikan id media sumber dan job potong bila ada.
 * - Koneksi putus: otomatis menyinkronkan offset (HEAD) lalu melanjutkan, sampai MAX_RETRIES.
 * - Halaman dimuat ulang / file dipilih lagi: dilanjutkan dari offset server (kunci = nama+ukuran+waktu ubah).
 */
export async function tusUpload(file: File, opts: TusOptions): Promise<TusUploadResult> {
  const { onProgress, onResume, signal } = opts;
  const chunk = opts.chunkSize ?? DEFAULT_CHUNK;
  const key = fingerprint(file, opts.trim);
  let url = storage.get(key);
  if (url && !isTusUploadUrl(url)) {
    storage.del(key); // nilai resume asing/rusak: mulai upload baru, jangan pernah diikuti
    url = null;
  }
  let offset = 0;

  if (url) {
    try {
      const r = await head(url, signal);
      if (r.ok) {
        const done = r.headers.get('X-Genvora-Media-Id');
        if (done) {
          storage.del(key);
          onProgress(file.size, file.size);
          return { mediaId: done, trimJobId: r.headers.get('X-Genvora-Trim-Job-Id'), trimError: r.headers.get('X-Genvora-Trim-Error') === '1' };
        }
        offset = Number(r.headers.get('Upload-Offset') ?? 0) || 0;
        if (offset > 0) onResume?.(offset);
      } else {
        url = null;
        storage.del(key);
      }
    } catch (e) {
      if (signal?.aborted) throw e;
      url = null;
    }
  }

  if (!url) {
    const res = await fetch('/api/tus', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { ...TUS, 'Upload-Length': String(file.size), 'Upload-Metadata': encodeMetadata(file.name, opts.trim) },
      signal,
    });
    if (res.status === 401) notifyUnauthorized();
    if (res.status !== 201) throw await errorFrom(res);
    url = res.headers.get('Location');
    if (!isTusUploadUrl(url)) throw new ApiError('Server tidak mengirim lokasi upload yang sah.', 0);
    storage.set(key, url);
    offset = 0;
  }

  onProgress(offset, file.size);
  let retries = 0;
  let mediaId: string | null = null;
  let trimJobId: string | null = null;
  let trimError = false;

  while (offset < file.size) {
    const end = chunkEnd(offset, file.size, chunk);
    try {
      const r = await patchChunk(url, offset, file.slice(offset, end), (n) => onProgress(offset + n, file.size), signal);
      if (r.status === 204) {
        offset = r.offset;
        retries = 0;
        mediaId = r.mediaId ?? mediaId;
        trimJobId = r.trimJobId ?? trimJobId;
        trimError = trimError || r.trimError;
        onProgress(offset, file.size);
        continue;
      }
      if (r.status === 409) {
        // offset tidak sinkron (mis. potongan sebelumnya sebagian diterima): ambil offset server
        const h = await head(url, signal);
        if (!h.ok) throw new ApiError('Sesi upload tidak ditemukan.', h.status);
        offset = Number(h.headers.get('Upload-Offset') ?? 0) || 0;
        if (++retries > MAX_RETRIES) throw new ApiError('Offset upload terus tidak sinkron.', 409);
        continue;
      }
      if (r.status === 401) notifyUnauthorized();
      storage.del(key); // kesalahan permanen (413/415/…): mulai ulang dari nol saat dicoba lagi
      let msg = `Upload gagal (${r.status})`;
      try {
        msg = JSON.parse(r.body)?.error?.message ?? msg;
      } catch {
        /* bukan JSON */
      }
      throw new ApiError(msg, r.status);
    } catch (e) {
      if (e instanceof ApiError) throw e;
      // kegagalan jaringan: coba lagi dengan backoff, sinkronkan offset dulu
      if (signal?.aborted || ++retries > MAX_RETRIES) throw new ApiError('Koneksi terputus. Pilih file yang sama lagi untuk melanjutkan.', 0);
      await sleep(backoffMs(retries - 1), signal);
      try {
        const h = await head(url, signal);
        if (h.ok) {
          offset = Number(h.headers.get('Upload-Offset') ?? offset) || offset;
          mediaId = h.headers.get('X-Genvora-Media-Id') ?? mediaId;
          trimJobId = h.headers.get('X-Genvora-Trim-Job-Id') ?? trimJobId;
          trimError = trimError || h.headers.get('X-Genvora-Trim-Error') === '1';
        }
      } catch {
        /* coba lagi di iterasi berikutnya */
      }
    }
  }

  storage.del(key);
  if (!mediaId || (opts.trim && !trimJobId && !trimError)) {
    const h = await head(url, signal);
    mediaId = h.headers.get('X-Genvora-Media-Id') ?? mediaId;
    trimJobId = h.headers.get('X-Genvora-Trim-Job-Id') ?? trimJobId;
    trimError = trimError || h.headers.get('X-Genvora-Trim-Error') === '1';
  }
  if (!mediaId) throw new ApiError('Upload selesai tetapi server tidak memberi id media.', 0);
  return { mediaId, trimJobId, trimError };
}
