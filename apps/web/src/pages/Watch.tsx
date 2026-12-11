import { useCallback, useEffect, useRef, useState } from 'react';
import { Link, useParams } from 'react-router-dom';
import { MediaFacts } from '../components/MediaFacts';
import { Player } from '../components/Player';
import { PrepareStatus } from '../components/PrepareStatus';
import { TrackLanes } from '../components/TrackLanes';
import { TranscriptPanel } from '../components/TranscriptPanel';
import { useJobs } from '../hooks/useJobs';
import { useOptions } from '../hooks/useOptions';
import { needsRefresh, needsTranscriptRefresh } from '../lib/jobs';
import { languageLabel } from '../lib/options';
import { originalSubtitleVisible } from '../lib/transcript';
import { api } from '../services/api';
import type { MediaRecord } from '../types';
import { isPlayable } from '../types';

export function Watch() {
  const { id = '' } = useParams();
  const { jobFor } = useJobs();
  const { effective } = useOptions();
  const videoRef = useRef<HTMLVideoElement>(null);
  const [time, setTime] = useState(0);
  const [rec, setRec] = useState<MediaRecord | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setRec(null);
    setError(null);
    api.getMedia(id).then(setRec).catch((e: Error) => setError(e.message));
  }, [id]);

  // Konversi selesai -> ambil rekaman terbaru agar pemutar muncul tanpa muat ulang halaman.
  const job = jobFor(id, 'prepare_playback');
  const tJob = jobFor(id, 'transcribe');
  const reload = useCallback(() => api.getMedia(id).then(setRec).catch(() => undefined), [id]);
  useEffect(() => {
    if (needsRefresh(rec, job) || needsTranscriptRefresh(rec, tJob)) void reload();
  }, [rec, job?.status, job?.id, tJob?.status, tJob?.id, reload]);

  if (error)
    return (
      <>
        <h1>Video tidak ditemukan</h1>
        <p className="alert" role="alert">
          {error}
        </p>
        <Link to="/library">Kembali ke pustaka</Link>
      </>
    );
  if (!rec) return <p className="muted">Memuat…</p>;

  return (
    <>
      <h1 className="truncate">{rec.display_name}</h1>
      {isPlayable(rec) ? (
        <Player
          key={rec.playback_file ?? 'asli'}
          src={api.streamUrl(rec.id)}
          videoRef={videoRef}
          onTime={setTime}
          subtitle={
            rec.transcript && originalSubtitleVisible(effective.subtitle_mode)
              ? { src: api.transcriptUrl(rec.id, 'vtt'), lang: rec.transcript.language, label: languageLabel(rec.transcript.language) }
              : null
          }
        />
      ) : (
        <div className="stage stage-empty">
          <p>Format video ini belum bisa diputar langsung di browser.</p>
          <PrepareStatus rec={rec} />
        </div>
      )}
      <TrackLanes />
      <TranscriptPanel rec={rec} videoRef={videoRef} time={time} onChanged={reload} />
      <MediaFacts rec={rec} />
    </>
  );
}
