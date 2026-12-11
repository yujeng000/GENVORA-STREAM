import { DragEvent, useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { MediaFacts } from '../components/MediaFacts';
import { PrepareStatus } from '../components/PrepareStatus';
import { formatBytes } from '../lib/format';
import { api } from '../services/api';
import { tusUpload } from '../services/tus';
import type { MediaRecord } from '../types';

type Phase = 'idle' | 'uploading' | 'done' | 'error';

export function Upload() {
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
      const id = await tusUpload(f, {
        onProgress: (loaded, total) => setProgress({ loaded, total }),
        onResume: setResumedFrom,
        signal: abort.current.signal,
      });
      setResult(await api.getMedia(id));
      setPhase('done');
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
      <h1>Unggah video</h1>
      <p className="lead">MP4, WebM, MKV, atau MOV. Upload dapat dilanjutkan bila terputus, dan file asli disimpan apa adanya.</p>

      <div
        className="drop"
        data-active={dragging}
        onDragOver={(e) => {
          e.preventDefault();
          setDragging(true);
        }}
        onDragLeave={() => setDragging(false)}
        onDrop={onDrop}
      >
        <p>Seret file video ke sini</p>
        <button className="btn" onClick={() => input.current?.click()} disabled={phase === 'uploading'}>
          Pilih file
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
        <section className="block">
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
