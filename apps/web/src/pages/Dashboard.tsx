import { useEffect, useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import { Icon, type IconName } from '../components/Icon';
import { JOB_ICON, Orb } from '../components/Orb';
import { TrackLanes } from '../components/TrackLanes';
import { UploadDropzone } from '../components/UploadDropzone';
import { useJobs } from '../hooks/useJobs';
import { activeJob, jobPercent, jobSubject, mediaStatusLabel, mediaSummary, orbState, recentActivity } from '../lib/dashboard';
import { formatBytes, formatDate, formatDuration, resolutionLabel } from '../lib/format';
import { KIND_LABEL, progressLabel } from '../lib/jobs';
import { api } from '../services/api';
import type { Health, Job, MediaRecord } from '../types';
import { isActiveJob } from '../types';

/**
 * Beranda v0.9 mengikuti komposisi referensi — hero orb, Status Sistem,
 * import dashed, Fitur Utama, Aktivitas Terbaru, Proses Aktif — tetapi
 * setiap angka dan status berasal dari health, daftar media, atau job/SSE.
 * Yang tidak dimiliki backend tidak ditampilkan: CPU/RAM/persen penyimpanan
 * dan sparkline sistem, thumbnail, notifikasi, avatar, tema alternatif,
 * Pro/Upgrade, tombol merek situs, AVI, jeda job, ETA, dan klaim suara.
 */

const HERO_LINKS: { label: string; icon: IconName; to: string; aria: string }[] = [
  { label: 'Transcribe', icon: 'transcribe', to: '/subtitles', aria: 'Transcribe — subtitle dan transkrip' },
  { label: 'Translate', icon: 'translate', to: '/library', aria: 'Translate — terjemahan per video di Pustaka' },
  { label: 'Dub', icon: 'dub', to: '/library', aria: 'Dub — dubbing per video di Pustaka' },
  { label: 'Stream', icon: 'stream', to: '/stream', aria: 'Stream — streaming online' },
];

const FEATURES: { title: string; text: string; icon: IconName; to: string }[] = [
  { title: 'Transkripsi & Subtitle', text: 'Ubah ucapan menjadi teks', icon: 'transcribe', to: '/subtitles' },
  { title: 'Terjemahan per video', text: 'Di halaman video di Pustaka', icon: 'translate', to: '/library' },
  { title: 'Dubbing per video', text: 'Dari hasil terjemahan', icon: 'dub', to: '/library' },
  { title: 'Streaming online', text: 'Tautan langsung atau HLS', icon: 'stream', to: '/stream' },
];

function StatusTile({ icon, label, value, sub, ok }: { icon: IconName; label: string; value: string; sub: string; ok: boolean }) {
  return (
    <div className="status-tile" data-ok={ok}>
      <span className="status-tile-icon">
        <Icon name={icon} />
      </span>
      <span className="status-tile-text">
        <small>{label}</small>
        <strong className="truncate">{value}</strong>
        <span className="muted">{sub}</span>
      </span>
    </div>
  );
}

function SystemStatus({ health, offline, media, active, live }: { health: Health | null; offline: boolean; media: MediaRecord[] | null; active: number; live: boolean }) {
  const summary = media ? mediaSummary(media) : null;
  const transcription = health?.features.transcription;
  return (
    <section className="glass-panel system-status" aria-label="Status sistem">
      <div className="panel-head">
        <h2>Status Sistem</h2>
        <span className="online-pill" data-ok={health !== null}>
          <i aria-hidden="true" />
          {health ? 'Online' : offline ? 'Tidak terhubung' : 'Memeriksa…'}
        </span>
      </div>
      {offline ? (
        <p className="alert" role="alert">
          Backend tidak terhubung. Jalankan <code>cargo run -p genvora-core</code> di folder proyek.
        </p>
      ) : health ? (
        <>
          <div className="status-tiles">
            <StatusTile icon="server" label="Backend" value={`v${health.version}`} sub="Aktif" ok />
            <StatusTile
              icon="film"
              label="FFmpeg"
              value={health.ffmpeg && health.ffprobe ? 'Tersedia' : 'Belum lengkap'}
              sub={health.ffmpeg && health.ffprobe ? 'FFprobe tersedia, konversi aktif' : !health.ffprobe ? 'FFprobe tidak ditemukan: upload akan ditolak' : 'FFmpeg tidak ditemukan: konversi format tidak tersedia'}
              ok={health.ffmpeg && health.ffprobe}
            />
            <StatusTile
              icon="transcribe"
              label="Transkripsi"
              value={transcription?.available ? (transcription.engine ?? 'Aktif') : 'Belum aktif'}
              sub={transcription?.available ? `Model ${transcription.model ?? '—'}` : (transcription?.reason ?? 'Mesin tidak tersedia')}
              ok={!!transcription?.available}
            />
            <StatusTile icon="queue" label="Antrean" value={String(active)} sub={live ? 'Pekerjaan aktif, langsung' : 'Pekerjaan aktif, menyambung ulang…'} ok={live} />
          </div>
          {/* Fakta health yang tidak menjadi tile tetap terlihat, bukan tooltip. */}
          <ul className="status status-details">
            <li data-ok={health.features.relay}>{health.features.relay ? 'Relay server aktif' : 'Relay server tidak diaktifkan'}</li>
            {health.features.ytdlp ? (
              <li data-ok={health.features.ytdlp_installed}>
                {health.features.ytdlp_installed ? 'Impor dari tautan aktif (yt-dlp)' : 'Impor dari tautan aktif, tetapi yt-dlp belum terpasang'}
              </li>
            ) : (
              <li data-ok="false">Impor dari situs tidak diaktifkan; tautan langsung dan HLS tetap bisa diputar</li>
            )}
            <li data-ok={health.features.auth_required}>{health.features.auth_required ? 'Dilindungi kata sandi' : 'Tanpa kata sandi (hanya aman di komputer ini)'}</li>
            <li data-ok="true">Batas upload {formatBytes(health.max_upload_bytes)}</li>
            {summary && (
              <li data-ok="true">
                {summary.count} video · ukuran file asli {formatBytes(summary.originalBytes)}
              </li>
            )}
            <li data-ok={live}>{live ? 'Koneksi langsung terhubung' : 'Koneksi langsung terputus, menyambung ulang…'}</li>
          </ul>
        </>
      ) : (
        <p className="muted">Memeriksa…</p>
      )}
    </section>
  );
}

/** Gelombang dekoratif deterministik; bukan analisis audio video. */
const WAVE_BARS = [22, 38, 55, 34, 68, 88, 60, 42, 74, 96, 70, 48, 82, 58, 36, 64, 90, 72, 44, 62, 80, 52, 34, 56, 76, 46, 30, 48, 66, 40, 26, 38];

function ActiveProcess({ job, media, active, live }: { job: Job | null; media: MediaRecord[] | null; active: number; live: boolean }) {
  const { cancel } = useJobs();
  const [error, setError] = useState<string | null>(null);
  const ringR = 66;
  const ringC = 2 * Math.PI * ringR;
  const percent = job?.status === 'running' ? jobPercent(job) : null;

  return (
    <section className="glass-panel active-process" aria-label="Proses aktif">
      <div className="panel-head">
        <h2>
          <Icon name="bolt" className="panel-title-icon" />
          Proses Aktif
        </h2>
        {active > 1 && <span className="muted">{active - 1} pekerjaan aktif lain</span>}
      </div>
      {!job ? (
        <div className="active-empty">
          <Orb variant="small" phase="idle" live={live} />
          <div>
            <p>
              <strong>{live ? 'Tidak ada proses aktif' : 'Koneksi langsung terputus'}</strong>
            </p>
            <p className="muted">{live ? 'Pekerjaan baru akan muncul di sini secara langsung.' : 'Menyambung ulang… data job terakhir tetap ada di Antrean.'}</p>
            <Link className="btn" to="/queue">
              Lihat Antrean
              <Icon name="arrow" />
            </Link>
          </div>
        </div>
      ) : (
        <div className="active-body">
          <div
            className="progress-ring"
            data-status={job.status}
            {...(percent !== null
              ? { role: 'progressbar', 'aria-label': `${KIND_LABEL[job.kind]} ${jobSubject(job, media)}`, 'aria-valuenow': percent, 'aria-valuemin': 0, 'aria-valuemax': 100 }
              : {})}
          >
            <svg viewBox="0 0 160 160" aria-hidden="true" focusable="false">
              <circle cx="80" cy="80" r={ringR} className="progress-ring-track" />
              {percent !== null && (
                <circle
                  cx="80"
                  cy="80"
                  r={ringR}
                  className="progress-ring-value"
                  strokeDasharray={ringC}
                  strokeDashoffset={ringC * (1 - percent / 100)}
                  transform="rotate(-90 80 80)"
                />
              )}
            </svg>
            <span className="progress-ring-center">{percent !== null ? <strong>{percent}%</strong> : <Icon name={JOB_ICON[job.kind]} />}</span>
          </div>
          <div className="active-text">
            <p className="active-kind">{KIND_LABEL[job.kind]}</p>
            <p className="truncate" title={jobSubject(job, media)}>
              {jobSubject(job, media)}
            </p>
            <p className="muted">{live ? progressLabel(job) : 'Menyambung ulang…'}</p>
            <div className="active-wave" data-running={job.status === 'running' && live} aria-hidden="true">
              {WAVE_BARS.map((h, i) => (
                <i key={i} style={{ height: `${h}%` }} />
              ))}
            </div>
            {error && (
              <p className="alert" role="alert">
                {error}
              </p>
            )}
            <div className="actions">
              <Link className="btn" to="/queue">
                Lihat Detail
                <Icon name="arrow" />
              </Link>
              {job.media_id && media?.some((m) => m.id === job.media_id) && (
                <Link className="btn" to={`/watch/${job.media_id}`}>
                  Buka video
                </Link>
              )}
              {/* Job hanya dapat dibatalkan; tidak ada jeda job di backend. */}
              <button className="btn" onClick={() => cancel(job.id).then(() => setError(null)).catch((e: Error) => setError(e.message))}>
                Batalkan
              </button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

export function Dashboard() {
  const { jobs, active, live } = useJobs();
  const [health, setHealth] = useState<Health | null>(null);
  const [offline, setOffline] = useState(false);
  const [media, setMedia] = useState<MediaRecord[] | null>(null);
  const [mediaError, setMediaError] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const [now, setNow] = useState(() => Math.floor(Date.now() / 1000));

  useEffect(() => {
    api.health().then(setHealth).catch(() => setOffline(true));
  }, []);

  // Muat ulang saat job selesai (impor/konversi mengubah rekaman) dan sesudah
  // upload dari Beranda; tanpa polling.
  const finished = jobs.filter((j) => j.status === 'succeeded').length;
  useEffect(() => {
    api
      .listMedia()
      .then((items) => {
        setMedia(items);
        setMediaError(false);
      })
      .catch(() => setMediaError(true));
  }, [finished, reloadKey]);

  const orb = useMemo(() => orbState(jobs, live, now), [jobs, live, now]);

  // Jam UI hanya berjalan untuk keluar dari keadaan terminal sesaat.
  useEffect(() => {
    if (orb.phase === 'idle' || orb.phase === 'running' || orb.phase === 'queued') return;
    const timer = window.setInterval(() => setNow(Math.floor(Date.now() / 1000)), 1000);
    return () => window.clearInterval(timer);
  }, [orb.phase]);

  const items = media ?? [];
  const activity = recentActivity(items, jobs);
  const current = activeJob(jobs);
  const linkText = !health
    ? 'Tautan langsung atau HLS'
    : health.features.ytdlp && health.features.ytdlp_installed
      ? 'Langsung, HLS, atau impor dari situs'
      : health.features.ytdlp
        ? 'Langsung atau HLS; impor situs belum siap'
        : 'Tautan langsung atau HLS';

  return (
    <div className="dash">
      <div className="dash-hero">
        <header className="hero">
          <Orb variant="hero" phase={orb.phase} kind={orb.job?.kind ?? null} percent={orb.percent} live={live} />
          <div className="hero-copy">
            <h1>
              GenVora-<em>Stream</em>
            </h1>
            <p className="hero-tagline">AI-Powered Video Processing Made Simple</p>
            <p className="lead">Putar video dari tautan atau file lokal. Terjemahan dan dubbing bisa Anda matikan kapan saja, dan video asli tidak pernah diubah.</p>
            <p className="orb-status" data-phase={orb.phase} data-live={live}>
              <i aria-hidden="true" />
              <span className="truncate">{orb.job ? `${orb.label} · ${jobSubject(orb.job, media)}` : orb.label}</span>
            </p>
            <nav className="hero-links" aria-label="Pintasan fitur">
              {HERO_LINKS.map((item) => (
                <Link key={item.label} to={item.to} aria-label={item.aria}>
                  <Icon name={item.icon} />
                  {item.label}
                </Link>
              ))}
            </nav>
          </div>
        </header>
        <SystemStatus health={health} offline={offline} media={media} active={active} live={live} />
      </div>

      <div className="dash-import-grid">
        <section aria-label="Import video">
          <UploadDropzone
            onUploaded={() => setReloadKey((k) => k + 1)}
            aside={
              <>
                <span className="drop-or" aria-hidden="true">
                  atau
                </span>
                <div className="drop-link">
                  {/* yt-dlp backend generik dan opt-in: satu aksi jujur, tanpa tombol merek situs. */}
                  <Link className="drop-link-card" to="/stream">
                    <span className="drop-link-icon">
                      <Icon name="link" />
                    </span>
                    <span>
                      <strong>Tautan video</strong>
                      <small className="muted">{linkText}</small>
                    </span>
                    <Icon name="arrow" />
                  </Link>
                  <p className="muted">Tautan dibuka di Streaming online; impor ke Pustaka butuh konfirmasi hak di sana.</p>
                </div>
              </>
            }
          />
        </section>

        <section className="glass-panel features" aria-label="Fitur utama">
          <div className="panel-head">
            <h2>
              <Icon name="spark" className="panel-title-icon" />
              Fitur Utama
            </h2>
          </div>
          <div className="feature-grid">
            {FEATURES.map((f) => (
              <Link key={f.title} className="feature-card" to={f.to}>
                <span className="feature-icon">
                  <Icon name={f.icon} />
                </span>
                <span>
                  <strong>{f.title}</strong>
                  <small className="muted">{f.text}</small>
                </span>
              </Link>
            ))}
          </div>
        </section>
      </div>

      <TrackLanes />

      <div className="dash-activity-grid">
        <section className="glass-panel recent" aria-label="Aktivitas terbaru">
          <div className="panel-head">
            <h2>
              <Icon name="history" className="panel-title-icon" />
              Aktivitas Terbaru
            </h2>
            <Link className="panel-more" to="/library">
              Lihat Semua
              <Icon name="arrow" />
            </Link>
          </div>
          {media === null && !mediaError ? (
            <p className="muted">Memuat…</p>
          ) : mediaError && items.length === 0 ? (
            <p className="alert" role="alert">
              Daftar video tidak dapat dimuat.
            </p>
          ) : activity.length === 0 ? (
            <p className="muted">Belum ada video. Mulai dari panel import di atas atau menu Unggah video.</p>
          ) : (
            <ul className="activity-rows">
              {activity.map(({ media: rec, job }) => {
                const percent = job?.status === 'running' ? jobPercent(job) : null;
                return (
                  <li key={rec.id}>
                    {/* Tile ikon/resolusi/durasi: backend tidak punya thumbnail, jadi tidak ada gambar stok. */}
                    <span className="media-tile" aria-hidden="true">
                      <Icon name="film" />
                      <small>{resolutionLabel(rec.info.video.width, rec.info.video.height)}</small>
                      <em>{formatDuration(rec.info.duration_secs)}</em>
                    </span>
                    <div className="row-main">
                      <Link to={`/watch/${rec.id}`} className="truncate" title={rec.display_name}>
                        {rec.display_name}
                      </Link>
                      <span className="activity-status" data-status={job && isActiveJob(job) ? job.status : job?.status === 'failed' ? 'failed' : 'ready'}>
                        <i aria-hidden="true" />
                        <span className="truncate">{mediaStatusLabel(rec, job)}</span>
                      </span>
                      {percent !== null && job ? (
                        <span className="activity-progress">
                          <span className="bar" role="progressbar" aria-label={`${KIND_LABEL[job.kind]} ${rec.display_name}`} aria-valuenow={percent} aria-valuemin={0} aria-valuemax={100}>
                            <i style={{ width: `${percent}%` }} />
                          </span>
                          <small className="muted">{percent}%</small>
                        </span>
                      ) : (
                        <span className="muted activity-meta">
                          {formatBytes(rec.size_bytes)} · {formatDate(rec.created_at)}
                        </span>
                      )}
                    </div>
                    <Link className="round-action" to={`/watch/${rec.id}`} aria-label={`Buka ${rec.display_name}`}>
                      <Icon name="play" />
                    </Link>
                  </li>
                );
              })}
            </ul>
          )}
        </section>

        <ActiveProcess job={current} media={media} active={active} live={live} />
      </div>
    </div>
  );
}
