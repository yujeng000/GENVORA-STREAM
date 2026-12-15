import { FormEvent, useCallback, useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { useJobs } from '../hooks/useJobs';
import { useOptions } from '../hooks/useOptions';
import { formatBytes, formatDuration } from '../lib/format';
import { LANGUAGES } from '../lib/options';
import { isMockChain } from '../lib/providers';
import { api } from '../services/api';
import type { CloudAssistedCandidate, CloudAssistedSession, Job, TranscriptionStatus, TranslationStatus } from '../types';

/**
 * Unduh terbantu GenVora-Cloud v1.0.0: pengguna membuka situs resmi sendiri,
 * login dan mengunduh di sana; GenVora hanya memantau folder unduhan operator
 * selama sesi ini, lalu mengimpor berkas video baru yang stabil ke Pustaka.
 * Tidak ada kata sandi, cookie, kode ekstraksi, atau persen unduhan browser
 * di sini — server memang tidak mengetahui persen itu.
 */

const ACTIVE = ['waiting', 'downloading', 'ready', 'choice_required'];

function candidateLabel(c: CloudAssistedCandidate): string {
  const bits = [formatBytes(c.size_bytes)];
  if (c.duration_secs != null) bits.push(formatDuration(c.duration_secs));
  if (c.width && c.height) bits.push(`${c.width}×${c.height}`);
  return bits.join(' · ');
}

function jobLabel(job: Job, doing: string, done: string): string {
  switch (job.status) {
    case 'queued':
      return `${doing}: menunggu antrean.`;
    case 'running':
      return `${doing}…`;
    case 'succeeded':
      return done;
    case 'failed':
      return job.error ?? `${doing} gagal.`;
    case 'cancelled':
      return `${doing} dibatalkan.`;
  }
}

export function AssistedDownload({ name, downloadsDir }: { name: string; downloadsDir: string | null }) {
  const { options, loaded } = useOptions();
  const { jobs } = useJobs();
  const [url, setUrl] = useState('');
  const [rights, setRights] = useState(false);
  const [language, setLanguage] = useState<string | null>(null);
  const [auto, setAuto] = useState(false);
  const [engine, setEngine] = useState<TranscriptionStatus | null>(null);
  const [engineError, setEngineError] = useState(false);
  const [translation, setTranslation] = useState<TranslationStatus | null>(null);
  const [session, setSession] = useState<CloudAssistedSession | null>(null);
  const [officialUrl, setOfficialUrl] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [createdJob, setCreatedJob] = useState<Job | null>(null);
  const [failedCandidate, setFailedCandidate] = useState<string | null>(null);
  const [finalSession, setFinalSession] = useState<CloudAssistedSession | 'unknown' | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Pilihan dibekukan saat sesi mulai, agar impor otomatis memakai persis yang dipilih.
  const choice = useRef<{ language: string; auto: boolean } | null>(null);
  const importStarted = useRef<string | null>(null);
  const polling = useRef(false);
  const finalChecked = useRef<string | null>(null);
  const currentSession = useRef<string | null>(null); // hasil polling sesi yang sudah direset diabaikan

  // Bahasa tujuan awal = global, tetapi hanya sesudah pengaturan benar-benar dimuat.
  useEffect(() => {
    if (loaded && language === null) setLanguage(LANGUAGES.some((l) => l.code === options.target_language) ? options.target_language : 'id');
  }, [loaded, language, options.target_language]);

  useEffect(() => {
    let gone = false;
    api
      .health()
      .then((h) => !gone && setEngine(h.features.transcription))
      .catch(() => !gone && setEngineError(true));
    api
      .translationStatus()
      .then((s) => !gone && setTranslation(s))
      .catch(() => !gone && setTranslation({ configured: false, available: false, provider: null, providers: [], retries: 0, reason: 'Status provider tidak dapat dimuat.' }));
    return () => {
      gone = true;
    };
  }, []);

  const job = createdJob ? (jobs.find((j) => j.id === createdJob.id) ?? createdJob) : null;

  const startImport = useCallback(async (s: CloudAssistedSession, candidateId: string) => {
    if (importStarted.current === s.session_id || !choice.current) return;
    importStarted.current = s.session_id; // satu percobaan berjalan per sesi, juga bila polling/render berulang
    setFailedCandidate(null);
    setBusy(true);
    setError(null);
    try {
      setCreatedJob(await api.cloudAssistedImport(s.session_id, candidateId, true, choice.current.language, choice.current.auto));
    } catch (err) {
      // POST gagal sebelum UI menerima job: sesi/kandidat yang sama boleh
      // dicoba lagi manual. failedCandidate menahan impor otomatis dan
      // polling agar kegagalan ini tidak berputar sendiri tiap detik.
      importStarted.current = null;
      setFailedCandidate(candidateId);
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  }, []);

  // Poll 1 dtk hanya selama sesi aktif dan impor belum dimulai; permintaan tidak ditumpuk.
  useEffect(() => {
    if (!session || createdJob || failedCandidate || importStarted.current === session.session_id || !ACTIVE.includes(session.state)) return;
    const id = session.session_id;
    const timer = window.setInterval(() => {
      if (polling.current) return;
      polling.current = true;
      api
        .cloudAssistedSession(id)
        .then((s) => {
          if (currentSession.current !== id) return;
          setSession((cur) => (cur?.session_id === id ? s : cur));
          setError(null);
        })
        .catch((err: Error) => {
          if (currentSession.current === id) setError(err.message);
        })
        .finally(() => {
          polling.current = false;
        });
    }, 1000);
    return () => window.clearInterval(timer);
  }, [session, createdJob, failedCandidate]);

  // Satu berkas siap = impor otomatis sekali; beberapa berkas menunggu pilihan pengguna.
  useEffect(() => {
    if (session?.state === 'ready' && session.candidates.length === 1 && !createdJob && !failedCandidate) void startImport(session, session.candidates[0].candidate_id);
  }, [session, createdJob, failedCandidate, startImport]);

  // Sesudah job sukses, tanya sesi sekali saja: hanya modul yang tahu apakah
  // berkas sumber benar-benar hilang, berubah sejak diklaim (message-nya
  // ditampilkan apa adanya), atau sesinya sudah tidak dikenal.
  useEffect(() => {
    if (!session || job?.status !== 'succeeded' || finalChecked.current === session.session_id) return;
    const id = session.session_id;
    finalChecked.current = id;
    api
      .cloudAssistedSession(id)
      .then((s) => {
        if (finalChecked.current === id) setFinalSession(s.session_id === id ? s : 'unknown');
      })
      .catch(() => {
        if (finalChecked.current === id) setFinalSession('unknown');
      });
  }, [session, job?.status]);

  async function start(e: FormEvent) {
    e.preventDefault();
    if (!language || !rights) return;
    setBusy(true);
    setError(null);
    try {
      const s = await api.cloudAssistedStart(url.trim(), rights);
      choice.current = { language, auto };
      importStarted.current = null;
      setSelected(null);
      setCreatedJob(null);
      setFailedCandidate(null);
      setFinalSession(null);
      finalChecked.current = null;
      currentSession.current = s.session_id;
      setOfficialUrl(s.open_url);
      setSession(s);
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  }

  async function cancel() {
    if (!session) return;
    setBusy(true);
    setError(null);
    try {
      setSession(await api.cloudAssistedCancel(session.session_id));
      setFailedCandidate(null); // sesi terbatalkan tidak menawarkan coba lagi
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  }

  async function reset() {
    // Upaya terbaik saja: sesi yang impornya gagal biasanya masih aktif di
    // modul, tetapi sesi hanya ada di memori modul — sesudah modul dimulai
    // ulang sesi itu hilang dan cancel pasti gagal. Kegagalan cancel tidak
    // boleh mengunci UI; keadaan lokal tetap dibersihkan, dan sesi baru
    // menggantikan sesi aktif lama yang belum diklaim di modul.
    currentSession.current = null;
    if (session && ACTIVE.includes(session.state) && job?.status !== 'succeeded') {
      setBusy(true);
      try {
        await api.cloudAssistedCancel(session.session_id);
      } catch {
        // sesi hilang/tidak terjangkau: lanjutkan reset lokal di bawah
      }
      setBusy(false);
    }
    setSession(null);
    setOfficialUrl(null);
    setSelected(null);
    setCreatedJob(null);
    setFailedCandidate(null);
    setFinalSession(null);
    finalChecked.current = null;
    setUrl('');
    setRights(false);
    setAuto(false);
    setError(null);
    choice.current = null;
    importStarted.current = null;
  }

  const engineText = engineError
    ? 'status mesin transkripsi tidak dapat dimuat'
    : !engine
      ? 'memeriksa mesin transkripsi…'
      : engine.available
        ? `mesin transkripsi tersedia${engine.model ? ` (${engine.model})` : ''}`
        : `mesin transkripsi tidak tersedia${engine.reason ? `: ${engine.reason}` : ''}`;
  const translationText = !translation
    ? 'memeriksa provider terjemahan…'
    : translation.available
      ? `provider terjemahan tersedia${isMockChain(translation.providers) ? ' (tiruan, bukan terjemahan sungguhan)' : ''}`
      : `provider terjemahan tidak tersedia${translation.reason ? `: ${translation.reason}` : ''}`;

  if (!session) {
    return (
      <div className="assisted-box">
        <h3>Unduh terbantu lewat situs resmi</h3>
        <p className="muted">
          Gratis dan tanpa kredensial di GenVora: Anda login, memasukkan kode ekstraksi, dan mengunduh sendiri di situs resmi {name}. GenVora hanya
          memantau folder unduhan{downloadsDir ? (
            <>
              {' '}
              <code>{downloadsDir}</code>
            </>
          ) : null}{' '}
          selama sesi ini, lalu memindahkan video barunya ke Pustaka. Tautan dari domain berbagi yang dikenali juga diterima dan akan dibuka di situs resmi —
          GenVora tidak menghubungi domain berbagi itu. Kata sandi dan cookie tidak pernah diminta atau dikirim ke GenVora.
        </p>
        <form onSubmit={start}>
          <label htmlFor="cloud-assisted-url">Tautan {name} untuk unduh terbantu</label>
          <div className="url-row">
            <input
              id="cloud-assisted-url"
              type="url"
              required
              value={url}
              onChange={(e) => {
                setUrl(e.target.value);
                setRights(false); // pernyataan hak berlaku untuk tautan yang ini, bukan tautan berikutnya
              }}
            />
          </div>
          <label htmlFor="cloud-assisted-language">Bahasa tujuan</label>
          <select id="cloud-assisted-language" value={language ?? ''} disabled={!loaded} onChange={(e) => setLanguage(e.target.value)}>
            {language === null && <option value="">Memuat pengaturan…</option>}
            {LANGUAGES.map((l) => (
              <option key={l.code} value={l.code}>
                {l.label}
              </option>
            ))}
          </select>
          <label className="check">
            <input type="checkbox" checked={auto} onChange={(e) => setAuto(e.target.checked)} />
            <span>Transkrip dan terjemahkan otomatis setelah impor, bila mesin dan provider-nya sehat.</span>
          </label>
          <p className="muted">
            Saat ini {engineText}; {translationText}.
            {loaded && !options.translation_enabled
              ? ' Terjemahan global sedang mati, jadi terjemahan otomatis dilewati; transkripsi otomatis tetap bisa jalan bila mesinnya sehat.'
              : ''}{' '}
            Impor ke Pustaka tetap bisa jalan walaupun salah satunya mati.
          </p>
          <label className="check">
            <input type="checkbox" checked={rights} onChange={(e) => setRights(e.target.checked)} />
            <span>Saya berhak mengunduh video ini (milik saya, berlisensi bebas, atau diizinkan oleh pemiliknya).</span>
          </label>
          <button className="btn btn-primary" disabled={busy || !rights || !url.trim() || !language}>
            {busy ? 'Memulai…' : 'Mulai unduh terbantu'}
          </button>
        </form>
        {error && (
          <p className="alert" role="alert">
            {error}
          </p>
        )}
      </div>
    );
  }

  const autoJobs = job?.status === 'succeeded' && job.media_id ? jobs.filter((j) => j.media_id === job.media_id && (j.kind === 'transcribe' || j.kind === 'translate')) : [];
  const jobDone = !!job && ['succeeded', 'failed', 'cancelled'].includes(job.status);
  const importFailed = !job && !!failedCandidate;
  const unknownSource = 'Status berkas di folder unduhan tidak diketahui; periksa folder itu sendiri bila salinannya perlu dihapus.';
  const finalNote =
    finalSession === null
      ? null
      : finalSession === 'unknown'
        ? unknownSource
        : finalSession.state !== 'completed'
          ? [finalSession.message, unknownSource].filter(Boolean).join(' ')
          : (finalSession.message ?? 'Salinan di folder unduhan sudah tidak ada.');

  return (
    <div className="assisted-box" aria-live="polite">
      <h3>Unduh terbantu lewat situs resmi</h3>
      {officialUrl && !job && ACTIVE.includes(session.state) && (
        <>
          <p className="muted">
            Buka tautan resmi ini, login dan unduh videonya sendiri di sana ke <code>{session.downloads_dir}</code>. Halaman ini memeriksa folder itu
            sendiri; berkas lama tidak disentuh.
          </p>
          <a className="btn btn-primary" href={officialUrl} target="_blank" rel="noopener noreferrer">
            Buka {name} resmi di tab baru
          </a>
        </>
      )}
      {!job && session.state === 'waiting' && <p className="muted">Menunggu berkas video baru di folder unduhan…</p>}
      {!job && session.state === 'downloading' && (
        <p className="muted">Unduhan browser terlihat ({session.in_progress} berkas sebagian). Menunggu sampai selesai dan stabil…</p>
      )}
      {!job && session.state === 'ready' && (
        <p className="muted">
          Satu video siap{session.candidates[0] ? `: ${session.candidates[0].name}` : ''}.{failedCandidate ? '' : ' Mengimpor ke Pustaka…'}
        </p>
      )}
      {!job && (session.state === 'claimed' || session.state === 'completed') && <p className="muted">Berkas sedang diimpor ke Pustaka…</p>}
      {!job && session.state === 'choice_required' && (
        <>
          <p className="muted">Beberapa video baru muncul. Pilih satu yang dimaksud; yang lain tetap di folder unduhan.</p>
          <fieldset className="field field-radio">
            <legend>Video baru di folder unduhan</legend>
            {session.candidates.map((c) => (
              <label key={c.candidate_id}>
                <input type="radio" name="cloud-assisted-candidate" value={c.candidate_id} checked={selected === c.candidate_id} onChange={() => setSelected(c.candidate_id)} />
                <span>
                  <strong>{c.name}</strong> <span className="muted">· {candidateLabel(c)}</span>
                </span>
              </label>
            ))}
          </fieldset>
          <button className="btn btn-primary" disabled={busy || !selected} onClick={() => selected && void startImport(session, selected)}>
            Impor berkas terpilih
          </button>
        </>
      )}
      {!job && session.state === 'expired' && <p className="alert" role="alert">Sesi unduh terbantu kedaluwarsa. {session.message ?? ''}</p>}
      {!job && session.state === 'cancelled' && <p className="muted">Pemantauan dibatalkan; berkas di folder unduhan tidak disentuh.</p>}
      {!job && session.message && session.state !== 'expired' && <p className="muted">{session.message}</p>}
      {!job && ACTIVE.includes(session.state) && importStarted.current !== session.session_id && (
        <button className="btn" disabled={busy} onClick={() => void cancel()}>
          Batalkan pemantauan
        </button>
      )}
      {job && (
        <div className="prepare import-status">
          <span>
            <strong>Impor unduh terbantu</strong> · {jobLabel(job, 'Mengimpor ke Pustaka', 'Selesai, video ada di Pustaka.')}
          </span>
          {job.status === 'succeeded' && job.media_id && (
            <Link className="btn btn-primary" to={`/watch/${job.media_id}`}>
              Buka video
            </Link>
          )}
        </div>
      )}
      {job?.status === 'succeeded' && finalNote && <p className="muted">{finalNote}</p>}
      {autoJobs.map((j) => (
        <p className="muted" key={j.id}>
          {j.kind === 'transcribe' ? jobLabel(j, 'Transkripsi otomatis', 'Transkripsi otomatis selesai.') : jobLabel(j, 'Terjemahan otomatis', 'Terjemahan otomatis selesai.')}
        </p>
      ))}
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {importFailed && failedCandidate && (
        <button className="btn btn-primary" disabled={busy} onClick={() => void startImport(session, failedCandidate)}>
          Coba lagi impor berkas yang sama
        </button>
      )}
      {(jobDone || importFailed || (!job && !!error) || session.state === 'expired' || session.state === 'cancelled' || session.state === 'completed') && (
        <button className="btn" disabled={busy} onClick={() => void reset()}>
          Mulai sesi baru
        </button>
      )}
    </div>
  );
}
