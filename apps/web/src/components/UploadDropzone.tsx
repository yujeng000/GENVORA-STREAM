import { DragEvent, ReactNode, useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { formatBytes } from '../lib/format';
import { api } from '../services/api';
import { tusUpload } from '../services/tus';
import type { MediaRecord } from '../types';
import { Icon } from './Icon';
import { MediaFacts } from './MediaFacts';
import { PrepareStatus } from './PrepareStatus';

type Phase = 'idle' | 'uploading' | 'done' | 'error';

interface Props {
  /** Aksi pendamping di dalam panel dashed (tautan video di Beranda); kosong di halaman Unggah. */
  aside?: ReactNode;
  /** Dipanggil sesudah upload benar-benar tersimpan, agar daftar di sekitarnya dapat dimuat ulang. */
  onUploaded?: (rec: MediaRecord) => void;
}

/**
 * Satu implementasi upload tus untuk Beranda dan `/upload` (v0.9): perilaku
 * drag & drop, progres byte, jeda, resume dengan memilih file sama, error,
 * dan hasil dipindahkan apa adanya dari halaman Unggah; service tus tidak
 * diubah. Tepat satu `input[type=file]` per halaman yang memakainya.
 */
export function UploadDropzone({ aside, onUploaded }: Props) {
  const [phase, setPhase] = useState<Phase>('idle');
  const [file, setFile] = useState<File | null>(null);
  const [progress, setProgress] = useState({ loaded: 0, total: 0 });
  const [resumedFrom, setResumedFrom] = useState<number | null>(null);
  const [result, setResult] = useState<MediaRecord | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [maxBytes, setMaxBytes] = useState<number | null>(null);
  const [dragging, setDragging] = useState(false);
  const abort = useRef<AbortController | null>(null);
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    api.health().then((h) => setMaxBytes(h.max_upload_bytes)).catch(() => undefined);
    return () => abort.current?.abort();
  }, []);

  async function start(f: File) {
    setFile(f);
    setResult(null);
    setError(null);
    setResumedFrom(null);
    if (maxBytes && f.size > maxBytes) {
      setPhase('error');
      setError(`File ${formatBytes(f.size)} melebihi batas ${formatBytes(maxBytes)}.`);
      return;
    }
    setProgress({ loaded: 0, total: f.size });
    setPhase('uploading');
    abort.current = new AbortController();
    try {
      const uploaded = await tusUpload(f, {
        onProgress: (loaded, total) => setProgress({ loaded, total }),
        onResume: setResumedFrom,
        signal: abort.current.signal,
      });
      const rec = await api.getMedia(uploaded.mediaId);
      setResult(rec);
      setPhase('done');
      onUploaded?.(rec);
    } catch (e) {
      setError((e as Error).message);
      setPhase('error');
    }
  }

  function onDrop(e: DragEvent) {
    e.preventDefault();
    setDragging(false);
    const f = e.dataTransfer.files?.[0];
    if (f && phase !== 'uploading') void start(f);
  }

  const pct = progress.total ? Math.min(100, Math.round((progress.loaded / progress.total) * 100)) : 0;

  return (
    <>
      <div
        className={aside ? 'drop drop-split' : 'drop'}
        data-active={dragging}
        onDragOver={(e) => {
          e.preventDefault();
          setDragging(true);
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={onDrop}
      >
        <div className="drop-main">
          <span className="drop-icon">
            <Icon name="cloud" />
          </span>
          <p className="drop-title">Import Video atau Drag &amp; Drop</p>
          {/* Format aktual backend: isi file divalidasi FFprobe dan AVI ditolak, jadi tidak disebut. */}
          <small className="muted">MP4, WebM, MKV, MOV, atau M4V. Isi file divalidasi; format yang belum cocok browser dapat disiapkan lewat konversi.</small>
          <button className="btn btn-primary" onClick={() => input.current?.click()} disabled={phase === 'uploading'}>
            <Icon name="folder" />
            Pilih File
          </button>
          <input
            ref={input}
            type="file"
            accept="video/*,.mkv,.mov,.mp4,.webm,.m4v"
            hidden
            onChange={(e) => {
              const f = e.target.files?.[0];
              e.target.value = '';
              if (f) void start(f);
            }}
          />
          {maxBytes && <small className="muted">Maksimal {formatBytes(maxBytes)}</small>}
        </div>
        {aside}
      </div>

      {file && phase === 'uploading' && (
        <div className="progress-wrap" aria-live="polite">
          <div className="progress-line">
            <span className="truncate">{file.name}</span>
            <span>
              {pct}% · {formatBytes(progress.loaded)} / {formatBytes(progress.total)}
            </span>
          </div>
          <div className="bar" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
            <i style={{ width: `${pct}%` }} />
          </div>
          {resumedFrom !== null && <p className="muted">Dilanjutkan dari {formatBytes(resumedFrom)}; bagian sebelumnya tidak dikirim ulang.</p>}
          <button className="btn" onClick={() => abort.current?.abort()}>
            Jeda
          </button>
        </div>
      )}

      {phase === 'error' && error && (
        <div className="alert" role="alert">
          {error}
          {file && !error.includes('melebihi') && <p className="muted">Pilih file yang sama lagi untuk melanjutkan dari bagian yang sudah terkirim.</p>}
        </div>
      )}

      {phase === 'done' && result && (
        <section className="block upload-result">
          <h2>{result.display_name}</h2>
          <MediaFacts rec={result} />
          <PrepareStatus rec={result} />
          <Link className="btn btn-primary" to={`/watch/${result.id}`}>
            Tonton sekarang
          </Link>
        </section>
      )}
    </>
  );
}
