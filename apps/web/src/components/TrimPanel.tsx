import { RefObject, useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
import { useJobs } from '../hooks/useJobs';
import { progressLabel } from '../lib/jobs';
import { clipLabel } from '../lib/trim';
import { api } from '../services/api';
import type { MediaRecord, TrimMode } from '../types';
import { Icon } from './Icon';
import { TrimModePicker, TrimRangeControls, TrimStorageWarning } from './TrimControls';

interface Props {
  rec: MediaRecord;
  videoRef: RefObject<HTMLVideoElement>;
  targetLanguage: string;
  playable: boolean;
}

/** Panel Potong bagian di Watch: endpoint sama dengan unggahan potong. */
export function TrimPanel({ rec, videoRef, targetLanguage, playable }: Props) {
  const { jobFor } = useJobs();
  const active = jobFor(rec.id, 'trim_video');
  const isActive = active && (active.status === 'queued' || active.status === 'running');
  const durationMs = rec.info.duration_secs ? Math.round(rec.info.duration_secs * 1000) : null;
  const hasAudio = rec.info.audio.length > 0;
  const [startMs, setStartMs] = useState(0);
  const [endMs, setEndMs] = useState(durationMs ?? 60_000);
  const [mode, setMode] = useState<TrimMode>(hasAudio ? 'trim_transcribe_translate' : 'trim_only');
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const segmentEnd = useState<{ value: number | null }>(() => ({ value: null }))[0];

  useEffect(() => {
    setStartMs(0);
    setEndMs(durationMs ?? 60_000);
    setMode(hasAudio ? 'trim_transcribe_translate' : 'trim_only');
    setMessage(null);
    setError(null);
    // Hanya saat media berganti; durasi rekaman yang sama tidak menggeser pilihan.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rec.id]);

  useEffect(() => {
    const v = videoRef.current;
    if (!v) return;
    const stop = () => {
      if (segmentEnd.value !== null && v.currentTime >= segmentEnd.value) {
        v.pause();
        segmentEnd.value = null;
      }
    };
    v.addEventListener('timeupdate', stop);
    return () => v.removeEventListener('timeupdate', stop);
  }, [videoRef, segmentEnd, rec.id, playable]);

  async function submit() {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      await api.trimMedia(rec.id, {
        start_ms: Math.round(startMs),
        end_ms: Math.round(endMs),
        mode,
        keep_original: false,
        target_language: mode === 'trim_transcribe_translate' ? targetLanguage : null,
      });
      setMessage('Pekerjaan Potong video masuk Antrean.');
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="block trim-panel" aria-label="Potong bagian">
      <div className="block-head">
        <h2>
          <Icon name="scissors" /> Potong bagian
        </h2>
        {clipLabel(rec) && <span className="tag tag-ok">{clipLabel(rec)}</span>}
        {isActive && <span className="tag">Sumber potongan</span>}
      </div>
      {rec.clip && (
        <p className="muted">
          Video ini adalah potongan dari {rec.clip.source_name}. Timestamp subtitle mulai dari awal potongan.
        </p>
      )}
      {isActive ? (
        <div role="status">
          <p>
            Potong video: {progressLabel(active)}
            {active.status === 'running' ? ` · ${Math.round(active.progress * 100)}%` : ''}
          </p>
          <p className="muted">Video asli dipertahankan sampai potongan berhasil terverifikasi. Batalkan lewat Antrean bila rentang salah.</p>
          <Link className="btn" to="/queue">
            Lihat Antrean
          </Link>
        </div>
      ) : (
        <>
          <TrimRangeControls
            idPrefix="watch-trim"
            durationMs={durationMs}
            startMs={startMs}
            endMs={endMs}
            onRange={(s, e) => {
              setStartMs(s);
              setEndMs(e);
            }}
            currentTimeMs={() => (videoRef.current && playable ? videoRef.current.currentTime * 1000 : null)}
            onPlaySegment={() => {
              const v = videoRef.current;
              if (!v) return;
              segmentEnd.value = endMs / 1000;
              v.currentTime = startMs / 1000;
              void v.play().catch(() => undefined);
            }}
            previewAvailable={playable}
            disabled={busy}
          />
          <TrimModePicker mode={mode} onMode={setMode} targetLanguage={targetLanguage} hasAudio={hasAudio} disabled={busy} name="watch-trim-mode" />
          <TrimStorageWarning />
          {message && (
            <p role="status">
              {message} <Link to="/queue">Lihat Antrean</Link>
            </p>
          )}
          {error && (
            <p className="alert" role="alert">
              {error}
            </p>
          )}
          <button type="button" className="btn btn-primary trim-submit" disabled={busy} onClick={() => void submit()}>
            <Icon name="scissors" /> {busy ? 'Mengantrekan…' : 'Potong video ini'}
          </button>
        </>
      )}
    </section>
  );
}
