import { useCallback, useEffect, useRef, useState } from 'react';
import { Link, useParams } from 'react-router-dom';
import { DubbingPanel } from '../components/DubbingPanel';
import { MediaFacts } from '../components/MediaFacts';
import { Player } from '../components/Player';
import { PrepareStatus } from '../components/PrepareStatus';
import { TranslationPanel } from '../components/TranslationPanel';
import { TrackLanes } from '../components/TrackLanes';
import { TranscriptPanel } from '../components/TranscriptPanel';
import { useJobs } from '../hooks/useJobs';
import { useOptions } from '../hooks/useOptions';
import { useTranslationStatus } from '../hooks/useTranslationStatus';
import { useTtsStatus } from '../hooks/useTtsStatus';
import { useVideoSettings } from '../hooks/useVideoSettings';
import type { AudioChoice } from '../lib/dubbing';
import { dubbingInfoFor, planAudio } from '../lib/dubbing';
import { needsRefresh, needsTranscriptRefresh } from '../lib/jobs';
import { applyOverrides, effectiveOptions } from '../lib/options';
import { isTerminal, planSubtitle } from '../lib/translation';
import { ApiError, api } from '../services/api';
import type { Dubbing, MediaRecord, Translation } from '../types';
import { isPlayable } from '../types';

export function Watch() {
  const { id = '' } = useParams();
  const { jobFor, cancel, retry, dub } = useJobs();
  const { options } = useOptions();
  const videoRef = useRef<HTMLVideoElement>(null);
  const [time, setTime] = useState(0);
  const [rec, setRec] = useState<MediaRecord | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [translation, setTranslation] = useState<Translation | null>(null);
  const [dubbing, setDubbing] = useState<Dubbing | null>(null);
  const [dubbingCheckedKey, setDubbingCheckedKey] = useState<string | null>(null);
  const [dubError, setDubError] = useState<string | null>(null);
  const [audioChoice, setAudioChoice] = useState<AudioChoice>('original');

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

  // Job dub bahasa ini saja: job bahasa lain tidak boleh menimpa panel (backend menolak job kedua dengan 409).
  const dubJob = jobFor(id, 'dub', target);
  const tts = useTtsStatus(`${dubJob?.id ?? ''}:${dubJob?.status ?? ''}`);
  useEffect(() => {
    if (isTerminal(dubJob)) void reload();
  }, [dubJob?.id, dubJob?.status, reload]);

  // Video atau bahasa tujuan berganti -> kembali ke audio asli; trek bahasa sebelumnya tidak ikut terbawa.
  useEffect(() => setAudioChoice('original'), [id, target]);

  // Ringkasan dubbing di metadata tidak divalidasi ulang backend, jadi trek hanya ditawarkan setelah
  // manifest dikonfirmasi GET /dubbing (404 = belum ada atau basi). Diperiksa ulang saat ringkasan,
  // terjemahan, atau job dub terminal berubah.
  const dubStamp = rec ? (dubbingInfoFor(rec, target)?.updated_at ?? null) : null;
  const dubKey = `${id}:${target}:${dubStamp ?? ''}:${trStamp ?? ''}:${isTerminal(dubJob) ? `${dubJob?.id}:${dubJob?.status}` : ''}`;
  useEffect(() => {
    setDubbing(null);
    if (dubStamp === null) {
      setDubbingCheckedKey(dubKey);
      return;
    }
    let cancelled = false;
    api
      .getDubbing(id, target)
      .then((d) => !cancelled && setDubbing(d))
      .catch((e: Error) => {
        // 404 adalah jawaban wajar (belum ada/basi); galat lain perlu terlihat.
        if (!cancelled && !(e instanceof ApiError && e.status === 404)) setDubError(e.message);
      })
      .finally(() => !cancelled && setDubbingCheckedKey(dubKey));
    return () => {
      cancelled = true;
    };
    // dubKey merangkum id/bahasa/cap waktu/job terminal yang menjadi alasan pemeriksaan ulang.
  }, [dubKey]);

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
  // Subtitle di atas tidak bergantung pada pilihan ini: ia selalu mengikuti pengaturan pengguna.
  const audioPlan = planAudio({ rec, eff, dubbing, choice: audioChoice });
  const dubAct = (fn: () => Promise<unknown>) =>
    fn()
      .then(() => setDubError(null))
      .catch((e: Error) => setDubError(e.message));

  return (
    <>
      <h1 className="truncate">{rec.display_name}</h1>
      {isPlayable(rec) ? (
        <Player
          key={rec.playback_file ?? 'asli'}
          src={api.streamUrl(rec.id)}
          videoRef={videoRef}
          onTime={setTime}
          subtitle={subtitlePlan.track}
          dubbingSrc={audioPlan.src}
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
      <DubbingPanel
        rec={rec}
        settings={settings}
        tts={tts}
        job={dubJob}
        dubbing={dubbing}
        dubbingChecked={dubbingCheckedKey === dubKey}
        audio={audioPlan}
        saving={saving}
        error={dubError}
        onSave={(next) => void save(next)}
        onAudioChoice={setAudioChoice}
        onCreate={(voice) => void dubAct(() => dub(id, voice))}
        onCancel={(jid) => void dubAct(() => cancel(jid))}
        onRetry={(jid) => void dubAct(() => retry(jid))}
        onDelete={(lang) =>
          void dubAct(() =>
            api.deleteDubbing(id, lang).then(() => {
              setAudioChoice('original');
              setDubbing(null);
              return reload();
            }),
          )
        }
      />
      <TranscriptPanel rec={rec} videoRef={videoRef} time={time} onChanged={reload} subtitleMode={eff.subtitle_mode} translation={translation} />
      <MediaFacts rec={rec} />
    </>
  );
}
