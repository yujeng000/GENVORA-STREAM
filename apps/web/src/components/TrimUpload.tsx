import { DragEvent, useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { useOptions } from '../hooks/useOptions';
import { formatBytes } from '../lib/format';
import { formatClockMs, TRIM_MODE_LABEL, validateTrimRange } from '../lib/trim';
import { api } from '../services/api';
import { tusUpload, type TusUploadResult } from '../services/tus';
import type { TrimMode } from '../types';
import { Icon } from './Icon';
import { TrimModePicker, TrimRangeControls, TrimStorageWarning } from './TrimControls';

type Phase = 'idle' | 'uploading' | 'paused' | 'done' | 'error';

/**
 * Unggah Potong bagian (v0.15.0): file dipilih dulu untuk pratinjau lokal,
 * belum diunggah. Satu klik Unggah dan proses potongan mengirim niat potong
 * lewat TUS; server memotong dan hanya potongan yang diproses lanjutan.
 */
export function TrimUpload() {
  const { options } = useOptions();
  const targetLanguage = options.target_language || 'id';
  const [file, setFile] = useState<File | null>(null);
  const [objectUrl, setObjectUrl] = useState<string | null>(null);
  const [durationMs, setDurationMs] = useState<number | null>(null);
  const [previewError, setPreviewError] = useState(false);
  const [startMs, setStartMs] = useState(0);
  const [endMs, setEndMs] = useState(60_000);
  const [mode, setMode] = useState<TrimMode>('trim_transcribe_translate');
  const [phase, setPhase] = useState<Phase>('idle');
  const [progress, setProgress] = useState({ loaded: 0, total: 0 });
  const [resumedFrom, setResumedFrom] = useState<number | null>(null);
  const [result, setResult] = useState<TusUploadResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [maxBytes, setMaxBytes] = useState<number | null>(null);
  const [dragging, setDragging] = useState(false);
  const [startedIntent, setStartedIntent] = useState<string | null>(null);
  const abort = useRef<AbortController | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const segmentEnd = useRef<number | null>(null);

  useEffect(() => {
    api.health().then((h) => setMaxBytes(h.max_upload_bytes)).catch(() => undefined);
    return () => abort.current?.abort();
  }, []);

  useEffect(() => () => {
    if (objectUrl) URL.revokeObjectURL(objectUrl);
  }, [objectUrl]);

  const intentKey = file ? `${file.name}:${file.size}:${file.lastModified}:${startMs}:${endMs}:${mode}:${targetLanguage}` : null;
  const intentChanged = startedIntent !== null && intentKey !== startedIntent && (phase === 'paused' || phase === 'error');
  const rangeError = validateTrimRange(startMs, endMs, durationMs);
  const pct = progress.total ? Math.min(100, Math.round((progress.loaded / progress.total) * 100)) : 0;

  function choose(f: File) {
    abort.current?.abort();
    setFile(f);
    setObjectUrl(URL.createObjectURL(f));
    setDurationMs(null);
    setPreviewError(false);
    setStartMs(0);
    setEndMs(60_000);
    setPhase('idle');
    setResult(null);
    setError(null);
    setResumedFrom(null);
    setStartedIntent(null);
    setProgress({ loaded: 0, total: f.size });
  }

  function onDrop(e: DragEvent) {
    e.preventDefault();
    setDragging(false);
    const f = e.dataTransfer.files?.[0];
    if (f && phase !== 'uploading') choose(f);
  }

  async function start() {
    if (!file || rangeError) return;
    if (maxBytes && file.size > maxBytes) {
      setPhase('error');
      setError(`File ${formatBytes(file.size)} melebihi batas ${formatBytes(maxBytes)}.`);
      return;
    }
    setError(null);
    setResult(null);
    setResumedFrom(null);
    setStartedIntent(intentKey);
    setProgress({ loaded: 0, total: file.size });
    setPhase('uploading');
    abort.current = new AbortController();
    try {
      const uploaded = await tusUpload(file, {
        onProgress: (loaded, total) => setProgress({ loaded, total }),
        onResume: setResumedFrom,
        signal: abort.current.signal,
        trim: { startMs, endMs, mode, targetLanguage },
      });
      setResult(uploaded);
      setPhase('done');
    } catch (e) {
      const message = (e as Error).message;
      if (abort.current?.signal.aborted || message.includes('dibatalkan')) {
        setPhase('paused');
        setError(null);
      } else {
        setError(message);
        setPhase('error');
      }
    }
  }

  function playSegment() {
    const v = video.current;
    if (!v || previewError) return;
    segmentEnd.current = endMs / 1000;
    v.currentTime = startMs / 1000;
    void v.play().catch(() => undefined);
  }

  return (
    <section className="trim-upload" aria-label="Unggah potong bagian">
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
        <div className="drop-main">
          <span className="drop-icon">
            <Icon name="scissors" />
          </span>
          <p className="drop-title">Pilih video untuk dipotong</p>
          <small className="muted">File belum diunggah saat dipilih. Atur rentang dulu, lalu klik Unggah dan proses potongan.</small>
          <button type="button" className="btn btn-primary" onClick={() => input.current?.click()} disabled={phase === 'uploading'}>
            <Icon name="folder" /> Pilih File
          </button>
          <input
            ref={input}
            type="file"
            accept="video/*,.mkv,.mov,.mp4,.webm,.m4v"
            hidden
            aria-label="Pilih file video untuk dipotong"
            onChange={(e) => {
              const f = e.target.files?.[0];
              e.target.value = '';
              if (f) choose(f);
            }}
          />
          {maxBytes && <small className="muted">Maksimal {formatBytes(maxBytes)}</small>}
        </div>
      </div>

      {file && (
        <div className="block trim-panel">
          <div className="block-head">
            <h2>
              <Icon name="scissors" /> Potong bagian
            </h2>
            <span className="muted">
              {file.name} · {formatBytes(file.size)}
              {durationMs ? ` · ${formatClockMs(durationMs)}` : ''}
            </span>
          </div>

          {!previewError && objectUrl ? (
            <video
              ref={video}
              className="trim-preview"
              src={objectUrl}
              controls
              preload="metadata"
              aria-label={`Pratinjau lokal ${file.name}`}
              onLoadedMetadata={(e) => {
                const d = e.currentTarget.duration;
                if (Number.isFinite(d) && d > 0) {
                  const ms = Math.round(d * 1000);
                  setDurationMs(ms);
                  setEndMs((cur) => (cur === 60_000 ? ms : Math.min(cur, ms)));
                } else {
                  setDurationMs(null);
                }
              }}
              onError={() => setPreviewError(true)}
              onTimeUpdate={(e) => {
                if (segmentEnd.current !== null && e.currentTarget.currentTime >= segmentEnd.current) {
                  e.currentTarget.pause();
                  segmentEnd.current = null;
                }
              }}
            />
          ) : (
            <p className="trim-warning" role="note">
              Firefox tidak dapat memutar pratinjau file ini. Itu tidak berarti file rusak; ketik waktu mulai dan selesai secara manual di bawah.
              Server tetap memvalidasi durasi dengan FFprobe sesudah unggah.
            </p>
          )}

          <TrimRangeControls
            idPrefix="upload-trim"
            durationMs={durationMs}
            startMs={startMs}
            endMs={endMs}
            onRange={(s, e) => {
              setStartMs(s);
              setEndMs(e);
            }}
            currentTimeMs={() => (video.current && !previewError ? video.current.currentTime * 1000 : null)}
            onPlaySegment={playSegment}
            previewAvailable={!previewError}
            disabled={phase === 'uploading'}
          />
          <TrimModePicker mode={mode} onMode={setMode} targetLanguage={targetLanguage} hasAudio={null} disabled={phase === 'uploading'} name="upload-trim-mode" />
          <TrimStorageWarning />
          {intentChanged && (
            <p className="trim-warning" role="note">
              Rentang atau mode berubah sesudah unggahan dijeda/gagal. Pilihan baru memulai unggah baru; sesi lama tidak diubah.
            </p>
          )}

          {phase === 'uploading' ? (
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
              <button type="button" className="btn" onClick={() => abort.current?.abort()}>
                Jeda
              </button>
            </div>
          ) : phase === 'done' && result ? (
            <div className="trim-result" role="status">
              {result.trimJobId ? (
                <>
                  <h3>Unggahan selesai, potongan masuk Antrean</h3>
                  <p className="muted">
                    {TRIM_MODE_LABEL[mode]} · {formatClockMs(startMs)}–{formatClockMs(endMs)}. Video asli sementara akan dihapus dari GenVora
                    sesudah potongan berhasil terverifikasi.
                  </p>
                  <Link className="btn btn-primary" to="/queue">
                    Lihat Antrean
                  </Link>
                </>
              ) : (
                <>
                  <h3>Video asli tersimpan, job potong belum dibuat</h3>
                  <p className="muted">
                    Rentang atau mode tidak cocok dengan hasil pemeriksaan server, jadi GenVora tidak menyatakan potongan berhasil. Perbaiki pilihan
                    lewat panel Potong bagian di halaman video tanpa mengunggah ulang.
                  </p>
                  <Link className="btn btn-primary" to={`/watch/${result.mediaId}`}>
                    Buka video dan perbaiki rentang
                  </Link>
                </>
              )}
            </div>
          ) : (
            <>
              {phase === 'paused' && <p className="muted">Unggahan dijeda. Pilih rentang dan mode yang sama untuk melanjutkan sesi yang sama.</p>}
              {error && (
                <p className="alert" role="alert">
                  {error}
                </p>
              )}
              <button type="button" className="btn btn-primary trim-submit" disabled={!!rangeError} onClick={() => void start()}>
                <Icon name="scissors" /> {phase === 'paused' && !intentChanged ? 'Lanjutkan unggahan potongan' : 'Unggah dan proses potongan'}
              </button>
            </>
          )}
        </div>
      )}
    </section>
  );
}
