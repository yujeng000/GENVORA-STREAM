import { useCallback, useEffect, useRef, useState } from 'react';
import { Link, useParams } from 'react-router-dom';
import { MediaFacts } from '../components/MediaFacts';
import { Player } from '../components/Player';
import { PrepareStatus } from '../components/PrepareStatus';
import { TranslationPanel } from '../components/TranslationPanel';
import { TrackLanes } from '../components/TrackLanes';
import { TranscriptPanel } from '../components/TranscriptPanel';
import { TrimPanel } from '../components/TrimPanel';
import { useJobs } from '../hooks/useJobs';
import { useOptions } from '../hooks/useOptions';
import { useTranslationStatus } from '../hooks/useTranslationStatus';
import { useVideoSettings } from '../hooks/useVideoSettings';
import { needsRefresh, needsTranscriptRefresh } from '../lib/jobs';
import { applyOverrides, effectiveOptions } from '../lib/options';
import { isTerminal, planSubtitle } from '../lib/translation';
import { clipLabel } from '../lib/trim';
import { api } from '../services/api';
import type { MediaRecord, Translation } from '../types';
import { isPlayable } from '../types';

export function Watch() {
  const { id = '' } = useParams();
  const { jobFor, cancel, retry } = useJobs();
  const { options } = useOptions();
  const videoRef = useRef<HTMLVideoElement>(null);
  const [time, setTime] = useState(0);
  const [rec, setRec] = useState<MediaRecord | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [translation, setTranslation] = useState<Translation | null>(null);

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

  // Pengaturan efektif video ini (global + override). Sebelum dimuat, pakai global agar subtitle tidak berkedip.
  const { settings, error: settingsError, saving, save } = useVideoSettings(id, JSON.stringify(options));
  const eff = settings?.effective ?? effectiveOptions(applyOverrides(options, rec?.overrides));
  const trJob = jobFor(id, 'translate');
  const provider = useTranslationStatus(`${trJob?.id ?? ''}:${trJob?.status ?? ''}`);

  // Job terjemahan selesai/gagal/dibatalkan -> ambil rekaman terbaru (ringkasan hasil) sekali per perubahan status.
  useEffect(() => {
    if (isTerminal(trJob)) void reload();
  }, [trJob?.id, trJob?.status, reload]);

  const target = eff.target_language;
  const trStamp = rec?.translations.find((t) => t.target_language === target)?.updated_at ?? null;
  useEffect(() => {
    setTranslation(null);
    if (trStamp !== null) api.getTranslation(id, target).then(setTranslation).catch(() => undefined);
  }, [id, target, trStamp]);

  const act = (fn: () => Promise<unknown>) =>
    fn()
      .then(() => setActionError(null))
      .catch((e: Error) => setActionError(e.message));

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

  const subtitlePlan = planSubtitle(rec, eff);

  return (
    <>
      <h1 className="truncate">{rec.display_name}</h1>
      {clipLabel(rec) && <p><span className="tag tag-ok">{clipLabel(rec)}</span></p>}
      {isPlayable(rec) ? (
        <Player
          key={rec.playback_file ?? 'asli'}
          src={api.streamUrl(rec.id)}
          poster={api.thumbnailUrl(rec.id)}
          videoRef={videoRef}
          onTime={setTime}
          subtitle={subtitlePlan.track}
        />
      ) : (
        <div className="stage stage-empty">
          <p>Format video ini belum bisa diputar langsung di browser.</p>
          <PrepareStatus rec={rec} />
        </div>
      )}
      {subtitlePlan.note && <p className="muted">{subtitlePlan.note}</p>}
      <TrackLanes />
      <TranslationPanel
        rec={rec}
        settings={settings}
        provider={provider}
        job={trJob}
        translation={translation}
        saving={saving}
        error={settingsError ?? actionError}
        onSave={(next) => void save(next)}
        onTranslate={() => void act(() => api.translate(id).then(() => reload()))}
        onCancel={(jid) => void act(() => cancel(jid))}
        onRetry={(jid) => void act(() => retry(jid))}
        onDelete={(lang) => void act(() => api.deleteTranslation(id, lang).then(() => reload()))}
      />
      <TranscriptPanel rec={rec} videoRef={videoRef} time={time} onChanged={reload} subtitleMode={eff.subtitle_mode} translation={translation} />
      <TrimPanel rec={rec} videoRef={videoRef} targetLanguage={target} playable={isPlayable(rec)} />
      <MediaFacts rec={rec} />
    </>
  );
}
