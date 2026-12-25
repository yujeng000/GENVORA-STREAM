import { RefObject, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useJobs } from '../hooks/useJobs';
import { progressLabel } from '../lib/jobs';
import { activeSegmentIndex, formatTimecode, originalSubtitleVisible, seekTime } from '../lib/transcript';
import { LANGUAGES, languageLabel } from '../lib/options';
import { api } from '../services/api';
import type { MediaRecord, SubtitleMode, Transcript, TranscriptionStatus, Translation } from '../types';

interface Props {
  rec: MediaRecord;
  videoRef: RefObject<HTMLVideoElement>;
  time: number;
  /** Dipanggil setelah transkrip dihapus agar halaman memuat ulang rekaman. */
  onChanged: () => void;
  /** Mode subtitle efektif video ini (global + override). */
  subtitleMode: SubtitleMode;
  /** Terjemahan bahasa tujuan efektif, bila sudah ada. */
  translation?: Translation | null;
}

export function TranscriptPanel({ rec, videoRef, time, onChanged, subtitleMode, translation }: Props) {
  const { jobFor, transcribe, cancel, retry } = useJobs();
  // timeupdate video me-render ulang panel beberapa kali per detik; peta dan daftar
  // segmen di bawah hanya dibangun ulang bila isinya atau segmen aktif berubah.
  const trById = useMemo(
    () => new Map((translation?.segments ?? []).filter((x) => x.status === 'ok' && x.translation).map((x) => [x.id, x.translation as string])),
    [translation],
  );
  const [engine, setEngine] = useState<TranscriptionStatus | null>(null);
  const [transcript, setTranscript] = useState<Transcript | null>(null);
  const [language, setLanguage] = useState('auto');
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const listRef = useRef<HTMLOListElement>(null);

  const job = jobFor(rec.id, 'transcribe');
  const busy = job?.status === 'queued' || job?.status === 'running';
  const stamp = rec.transcript?.created_at ?? null;

  useEffect(() => {
    api.health().then((h) => setEngine(h.features.transcription)).catch(() => undefined);
  }, [busy]);

  useEffect(() => {
    setTranscript(null);
    if (stamp !== null) api.getTranscript(rec.id).then(setTranscript).catch((e: Error) => setError(e.message));
  }, [rec.id, stamp]);

  const idx = transcript ? activeSegmentIndex(transcript.segments, time) : -1;
  useEffect(() => {
    const list = listRef.current;
    const el = list?.children[idx] as HTMLElement | undefined;
    if (list && el) {
      // prefers-reduced-motion: lompat langsung tanpa animasi gulir.
      const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
      list.scrollTo({ top: el.offsetTop - list.clientHeight / 2 + el.clientHeight / 2, behavior: reduced ? 'auto' : 'smooth' });
    }
  }, [idx]);

  const act = (fn: () => Promise<unknown>) => fn().then(() => setError(null)).catch((e: Error) => setError(e.message));
  const seek = useCallback(
    (t: number) => {
      const v = videoRef.current;
      if (v) v.currentTime = seekTime(t);
    },
    [videoRef],
  );
  const segmentList = useMemo(
    () =>
      transcript && transcript.segments.length > 0 ? (
        <ol className="tp-list" ref={listRef} aria-label="Transkrip">
          {transcript.segments.map((s, i) => (
            <li key={s.id} data-active={i === idx}>
              <button onClick={() => seek(s.start)} aria-label={`Lompat ke ${formatTimecode(s.start)}`}>
                <time>{formatTimecode(s.start)}</time>
                <span>
                  {s.text}
                  {trById.has(s.id) && <em className="tr-line">{trById.get(s.id)}</em>}
                </span>
              </button>
            </li>
          ))}
        </ol>
      ) : null,
    [transcript, trById, idx, seek],
  );

  let body;
  if (rec.transcript) {
    body = (
      <>
        <div className="tp-head">
          <span>
            <strong>Transkrip</strong> · {languageLabel(rec.transcript.language)} · {rec.transcript.segment_count} segmen · model {rec.transcript.model}
          </span>
          <span className="tp-actions">
            <a className="btn" href={api.transcriptUrl(rec.id, 'srt')} download>
              Unduh SRT
            </a>
            <a className="btn" href={api.transcriptUrl(rec.id, 'vtt')} download>
              Unduh VTT
            </a>
            {confirming ? (
              <>
                <button className="btn btn-danger" onClick={() => act(() => api.deleteTranscript(rec.id).then(() => { setConfirming(false); onChanged(); }))}>
                  Ya, hapus
                </button>
                <button className="btn" onClick={() => setConfirming(false)}>
                  Batal
                </button>
              </>
            ) : (
              <button className="btn" onClick={() => setConfirming(true)}>
                Hapus &amp; ulangi
              </button>
            )}
          </span>
        </div>
        {!originalSubtitleVisible(subtitleMode) && (
          <p className="muted">Subtitle di video sedang tidak ditampilkan karena mode subtitle di Pengaturan adalah “{subtitleMode === 'off' ? 'tanpa subtitle' : 'terjemahan saja'}”.</p>
        )}
        {rec.transcript.segment_count === 0 && <p className="muted">Tidak ada ucapan yang terdeteksi.</p>}
        {segmentList}
      </>
    );
  } else if (busy && job) {
    const pct = Math.round(job.progress * 100);
    body = (
      <div className="prepare" aria-live="polite">
        <span>{progressLabel(job)}</span>
        {job.status === 'running' && (
          <div className="bar" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
            <i style={{ width: `${pct}%` }} />
          </div>
        )}
        <button className="btn" onClick={() => act(() => cancel(job.id))}>
          Batalkan
        </button>
      </div>
    );
  } else {
    const failed = job && (job.status === 'failed' || job.status === 'cancelled');
    const available = engine?.available ?? false;
    body = (
      <>
        {failed && job && (
          <div className="alert" role="alert">
            {job.status === 'failed' ? job.error ?? 'Transkripsi gagal.' : 'Transkripsi dibatalkan.'}{' '}
            <button className="btn" onClick={() => act(() => retry(job.id))}>
              Coba lagi
            </button>
          </div>
        )}
        <div className="tp-create">
          <label htmlFor="tp-lang">Bahasa ucapan</label>
          <select id="tp-lang" value={language} onChange={(e) => setLanguage(e.target.value)}>
            <option value="auto">Deteksi otomatis</option>
            {LANGUAGES.map((l) => (
              <option key={l.code} value={l.code}>
                {l.label}
              </option>
            ))}
          </select>
          <button className="btn btn-primary" disabled={!available} onClick={() => act(() => transcribe(rec.id, language === 'auto' ? null : language))}>
            Buat transkrip
          </button>
        </div>
        {engine && !available && (
          <p className="muted">
            Mesin transkripsi belum siap: {engine.reason ?? 'tidak tersedia'}. Jalankan <code>./scripts/engine.sh</code>, lalu muat ulang halaman ini.
          </p>
        )}
        {rec.info.audio.length === 0 && <p className="muted">Video ini tidak memiliki track audio.</p>}
      </>
    );
  }

  return (
    <section className="tp" aria-label="Transkrip dan subtitle">
      {body}
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
