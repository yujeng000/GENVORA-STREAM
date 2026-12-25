import { useEffect, useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../services/api';
import type { DashboardStats, Job, MediaRecord, ModuleStatus, SystemResources } from '../types';
import { useJobs } from '../hooks/useJobs';
import { Icon, type IconName } from '../components/Icon';
import { JOB_ICON } from '../components/Orb';
import { formatBytes, formatDuration } from '../lib/format';
import { KIND_LABEL, progressLabel, STATUS_LABEL } from '../lib/jobs';
import {
  chartPoints,
  dailySeries,
  dashboardKpis,
  formatAvgCompletion,
  jobPercent,
  jobSubject,
  liveActivity,
  orbState,
  relativeTime,
} from '../lib/dashboard';

/**
 * Beranda padat v0.14.0 rev3 (seperti referensi command center Akbar):
 * bar sambutan/aksi, empat KPI, grafik aktivitas pemrosesan 30 hari +
 * Aktivitas Langsung, lalu panel kecil Alur Teratas / Mesin AI /
 * Monitoring / Penyimpanan. Semua angka dari data nyata (daftar media,
 * agregat /api/dashboard/stats, modul, resource); yang belum termuat atau
 * tidak tersedia ditampilkan jujur, tidak pernah angka contoh.
 */

const num = (v: number | null) => (v == null ? '—' : v.toLocaleString('id-ID'));
const pct = (v: number | null | undefined) =>
  v == null || !Number.isFinite(v) ? 'tidak tersedia' : `${Math.round(v)}%`;

function Spark({ values, label }: { values: number[]; label: string }) {
  const max = Math.max(1, ...values);
  return (
    <svg className="kpi-spark" viewBox="0 0 100 32" preserveAspectRatio="none" role="img" aria-label={label}>
      <polyline points={chartPoints(values, 100, 32, max)} fill="none" strokeWidth="2" />
    </svg>
  );
}

function Kpi(props: { icon: IconName; label: string; value: string; sub: string; spark: number[]; sparkLabel: string }) {
  return (
    <section className="panel kpi-card" aria-label={props.label}>
      <div className="kpi-head">
        <span className="kpi-icon">
          <Icon name={props.icon} />
        </span>
        <span className="kpi-label">{props.label}</span>
      </div>
      <div className="kpi-value">{props.value}</div>
      <div className="kpi-foot">
        <span className="kpi-sub">{props.sub}</span>
        <Spark values={props.spark} label={props.sparkLabel} />
      </div>
    </section>
  );
}

function Ring({ percent, label }: { percent: number | null; label: string }) {
  const r = 26;
  const c = 2 * Math.PI * r;
  const filled = percent == null ? 0 : (Math.min(100, Math.max(0, percent)) / 100) * c;
  return (
    <svg className="stat-ring" viewBox="0 0 64 64" role="img" aria-label={label}>
      <circle className="ring-track" cx="32" cy="32" r={r} fill="none" strokeWidth="6" />
      <circle
        className="ring-value"
        cx="32"
        cy="32"
        r={r}
        fill="none"
        strokeWidth="6"
        strokeDasharray={`${filled.toFixed(1)} ${c.toFixed(1)}`}
        transform="rotate(-90 32 32)"
      />
      <text x="32" y="36" textAnchor="middle">
        {percent == null ? '—' : `${Math.round(percent)}%`}
      </text>
    </svg>
  );
}

function ActivityChart({ stats, now }: { stats: DashboardStats | null; now: Date }) {
  const series = useMemo(() => dailySeries(stats, now, 30), [stats, now]);
  const max = Math.max(1, ...series.map((d) => d.total));
  const total30 = series.reduce((sum, d) => sum + d.total, 0);
  const lines: { key: 'transcribe' | 'translate' | 'imports' | 'failed'; label: string; className: string }[] = [
    { key: 'transcribe', label: 'Transkripsi', className: 'line-transcribe' },
    { key: 'translate', label: 'Terjemahan', className: 'line-translate' },
    { key: 'imports', label: 'Impor', className: 'line-import' },
    { key: 'failed', label: 'Gagal', className: 'line-failed' },
  ];
  return (
    <section className="panel chart-panel" aria-label="Aktivitas pemrosesan 30 hari">
      <div className="panel-head">
        <h2>
          <Icon name="bolt" /> Aktivitas Pemrosesan
        </h2>
        <span className="panel-note">{stats ? `${total30.toLocaleString('id-ID')} pekerjaan · 30 hari` : 'memuat…'}</span>
      </div>
      <svg
        className="activity-chart"
        viewBox="0 0 600 190"
        preserveAspectRatio="none"
        role="img"
        aria-label={`Grafik pekerjaan per hari selama 30 hari, total ${total30}`}
      >
        {[0.25, 0.5, 0.75].map((f) => (
          <line key={f} className="chart-grid" x1="0" x2="600" y1={190 * f} y2={190 * f} />
        ))}
        {lines.map((line) => (
          <polyline
            key={line.key}
            className={line.className}
            points={chartPoints(series.map((d) => d[line.key]), 600, 190, max)}
            fill="none"
            strokeWidth="2.5"
          />
        ))}
      </svg>
      <div className="chart-axis" aria-hidden="true">
        <span>{series[0]?.label}</span>
        <span>{series[14]?.label}</span>
        <span>{series[29]?.label}</span>
      </div>
      <ul className="chart-legend">
        {lines.map((line) => (
          <li key={line.key}>
            <span className={`legend-dot ${line.className}`} /> {line.label}{' '}
            <strong>{series.reduce((sum, d) => sum + d[line.key], 0).toLocaleString('id-ID')}</strong>
          </li>
        ))}
      </ul>
      {stats && total30 === 0 && <p className="panel-empty">Belum ada pekerjaan dalam 30 hari terakhir.</p>}
    </section>
  );
}

function LiveActivity({ jobs, media, nowSecs }: { jobs: Job[]; media: MediaRecord[]; nowSecs: number }) {
  const items = liveActivity(jobs, 6);
  const names = new Map(media.map((m) => [m.id, m.display_name]));
  return (
    <section className="panel live-panel" aria-label="Aktivitas langsung">
      <div className="panel-head">
        <h2>
          <Icon name="history" /> Aktivitas Langsung
        </h2>
        <Link className="panel-link" to="/queue">
          Lihat antrean
        </Link>
      </div>
      {items.length === 0 ? (
        <p className="panel-empty">Belum ada pekerjaan. Unggah atau impor video untuk mulai.</p>
      ) : (
        <ul className="live-list">
          {items.map((job) => (
            <li key={job.id} className={`live-item status-${job.status}`}>
              <span className="live-icon">
                <Icon name={JOB_ICON[job.kind]} />
              </span>
              <span className="live-body">
                <span className="live-title">
                  {KIND_LABEL[job.kind]}
                  {job.media_id && names.get(job.media_id)
                    ? ` · ${names.get(job.media_id)}`
                    : jobSubject(job, media)
                      ? ` · ${jobSubject(job, media)}`
                      : ''}
                </span>
                <span className="live-meta">
                  {job.status === 'running' ? progressLabel(job) : STATUS_LABEL[job.status]} ·{' '}
                  {relativeTime(job.updated_at, nowSecs)}
                </span>
                {job.status === 'running' && (
                  <span
                    className="live-progress"
                    role="progressbar"
                    aria-valuenow={jobPercent(job)}
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-label={`Progres ${KIND_LABEL[job.kind]}`}
                  >
                    <span style={{ width: `${jobPercent(job)}%` }} />
                  </span>
                )}
              </span>
              {job.media_id && names.has(job.media_id) ? (
                <Link className="live-open" to={`/watch/${job.media_id}`} aria-label={`Buka video ${names.get(job.media_id)}`}>
                  <Icon name="arrow" />
                </Link>
              ) : null}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

const FLOW_ORDER = ['trim_video', 'transcribe', 'translate', 'import_url', 'import_cloud', 'prepare_playback'] as const;

function TopFlows({ stats, now }: { stats: DashboardStats | null; now: Date }) {
  const series = useMemo(() => dailySeries(stats, now, 30), [stats, now]);
  const sparkFor = (kind: (typeof FLOW_ORDER)[number]) =>
    series.map((d) =>
      kind === 'transcribe'
        ? d.transcribe
        : kind === 'translate'
          ? d.translate
          : kind === 'prepare_playback'
            ? d.prepare
            : kind === 'trim_video'
              ? d.trim
              : d.imports,
    );
  return (
    <section className="panel mini-panel" aria-label="Alur teratas">
      <div className="panel-head">
        <h2>
          <Icon name="queue" /> Alur Teratas
        </h2>
        <span className="panel-note">sukses/total</span>
      </div>
      <ul className="flow-list">
        {FLOW_ORDER.map((kind) => {
          const row = stats?.by_kind.find((k) => k.kind === kind);
          return (
            <li key={kind}>
              <span className="flow-name">
                <Icon name={JOB_ICON[kind]} /> {KIND_LABEL[kind]}
              </span>
              <Spark values={sparkFor(kind)} label={`Sparkline ${KIND_LABEL[kind]} 30 hari`} />
              <strong>{row ? `${row.succeeded.toLocaleString('id-ID')}/${row.total.toLocaleString('id-ID')}` : '—'}</strong>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function moduleState(modules: ModuleStatus[] | null, id: string): string {
  if (!modules) return 'memuat…';
  const m = modules.find((x) => x.id === id);
  if (!m) return 'tidak terdaftar';
  if (m.ready) return 'siap';
  return m.state === 'stopped' ? 'berhenti' : m.state === 'not_configured' ? 'belum dikonfigurasi' : m.state === 'status_only' ? 'per job' : m.state;
}

function AiEngines({ modules }: { modules: ModuleStatus[] | null }) {
  const rows: { icon: IconName; label: string; value: string }[] = [
    { icon: 'transcribe', label: 'Whisper', value: moduleState(modules, 'whisper') },
    { icon: 'translate', label: 'Hy-MT3', value: moduleState(modules, 'hymt3') },
    { icon: 'cloud', label: 'GenVora-Cloud', value: moduleState(modules, 'cloud') },
    { icon: 'film', label: 'FFmpeg/yt-dlp', value: moduleState(modules, 'tools') },
  ];
  const known = modules?.filter((m) => ['whisper', 'hymt3', 'cloud'].includes(m.id)) ?? [];
  const ready = known.filter((m) => m.ready).length;
  return (
    <section className="panel mini-panel" aria-label="Mesin AI">
      <div className="panel-head">
        <h2>
          <Icon name="spark" /> Mesin AI
        </h2>
        <Link className="panel-link" to="/providers">
          Lihat provider
        </Link>
      </div>
      <div className="engine-body">
        <Ring percent={known.length ? (ready / known.length) * 100 : null} label={`Modul siap ${ready} dari ${known.length}`} />
        <ul className="engine-list">
          {rows.map((row) => (
            <li key={row.label}>
              <span>
                <Icon name={row.icon} /> {row.label}
              </span>
              <strong className={row.value === 'siap' ? 'ok' : ''}>{row.value}</strong>
            </li>
          ))}
        </ul>
      </div>
      <p className="panel-note">
        Ring: modul siap {ready}/{known.length || '—'} (status nyata)
      </p>
    </section>
  );
}

function Monitoring({ resources }: { resources: SystemResources | null }) {
  const rows = [
    { label: 'CPU', value: pct(resources?.cpu.percent) },
    { label: 'RAM', value: pct(resources?.memory.percent) },
    { label: 'GPU', value: pct(resources?.gpu.percent) },
    {
      label: 'Network',
      value:
        resources?.network.rx_bytes_per_sec == null && resources?.network.tx_bytes_per_sec == null
          ? 'tidak tersedia'
          : `↓ ${formatBytes(resources?.network.rx_bytes_per_sec ?? 0)}/dtk ↑ ${formatBytes(resources?.network.tx_bytes_per_sec ?? 0)}/dtk`,
    },
  ];
  return (
    <section className="panel mini-panel resource-panel" aria-label="Monitoring sistem">
      <div className="panel-head">
        <h2>
          <Icon name="server" /> Monitoring
        </h2>
        <span className="panel-note">mesin lokal</span>
      </div>
      <div className="engine-body">
        <Ring percent={resources?.cpu.percent ?? null} label={`CPU ${pct(resources?.cpu.percent)}`} />
        <ul className="engine-list">
          {rows.map((row) => (
            <li key={row.label}>
              <span>{row.label}</span>
              <strong>{resources ? row.value : 'memuat…'}</strong>
            </li>
          ))}
        </ul>
      </div>
      <p className="panel-note">Ring: CPU saat ini; tidak terbaca = tidak tersedia</p>
    </section>
  );
}

function Storage({ media, resources }: { media: MediaRecord[]; resources: SystemResources | null }) {
  const originalBytes = media.reduce((sum, m) => sum + m.size_bytes, 0);
  const duration = media.reduce((sum, m) => sum + (m.info.duration_secs ?? 0), 0);
  const playable = media.filter((m) => m.browser_playable || m.playback_file).length;
  return (
    <section className="panel mini-panel" aria-label="Penyimpanan">
      <div className="panel-head">
        <h2>
          <Icon name="folder" /> Penyimpanan
        </h2>
        <Link className="panel-link" to="/library">
          Lihat pustaka
        </Link>
      </div>
      <div className="engine-body">
        <Ring percent={resources?.disk.percent ?? null} label={`Disk storage ${pct(resources?.disk.percent)}`} />
        <ul className="engine-list">
          <li>
            <span>Video asli</span>
            <strong>{formatBytes(originalBytes)}</strong>
          </li>
          <li>
            <span>Total durasi</span>
            <strong>{formatDuration(duration)}</strong>
          </li>
          <li>
            <span>Siap diputar</span>
            <strong>
              {playable.toLocaleString('id-ID')}/{media.length.toLocaleString('id-ID')}
            </strong>
          </li>
          <li>
            <span>Disk bebas</span>
            <strong>
              {resources?.disk.available_bytes == null ? 'tidak tersedia' : formatBytes(resources.disk.available_bytes)}
            </strong>
          </li>
        </ul>
      </div>
      <p className="panel-note">Ring: disk folder storage terpakai</p>
    </section>
  );
}

export function Dashboard() {
  const { jobs, live } = useJobs();
  const [media, setMedia] = useState<MediaRecord[]>([]);
  const [stats, setStats] = useState<DashboardStats | null>(null);
  const [modules, setModules] = useState<ModuleStatus[] | null>(null);
  const [resources, setResources] = useState<SystemResources | null>(null);
  const [now, setNow] = useState(() => new Date());

  useEffect(() => {
    let alive = true;
    const load = () => {
      api.listMedia().then((items) => alive && setMedia(items)).catch(() => {});
      api.dashboardStats().then((s) => alive && setStats(s)).catch(() => {});
      api.modules().then((m) => alive && setModules(m.modules)).catch(() => {});
      api.systemResources().then((r) => alive && setResources(r)).catch(() => {});
      setNow(new Date());
    };
    load();
    const timer = window.setInterval(load, 15000);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, []); // muat awal + interval 15 dtk; Aktivitas Langsung mengikuti jobs/SSE langsung

  const kpis = dashboardKpis(media, stats);
  const series = useMemo(() => dailySeries(stats, now, 30), [stats, now]);
  const state = orbState(jobs, live, Math.floor(now.getTime() / 1000));
  const hour = now.getHours();
  const greeting = hour < 11 ? 'Selamat pagi' : hour < 15 ? 'Selamat siang' : hour < 19 ? 'Selamat sore' : 'Selamat malam';

  return (
    <div className="page dashboard-page">
      <section className="panel welcome-bar" aria-label="Sambutan dan aksi cepat">
        <div className="welcome-text">
          <h1>{greeting}, Akbar</h1>
          <p>
            <span className={`status-dot ${live ? 'on' : 'off'}`} aria-hidden="true" />
            {live ? 'Terhubung' : 'Menyambung ulang…'} · {state.label}
            {kpis.active != null ? ` · ${kpis.active.toLocaleString('id-ID')} pekerjaan aktif` : ''}
          </p>
        </div>
        <span className="period-chip">30 hari terakhir</span>
        <div className="welcome-actions">
          <Link className="btn primary" to="/upload">
            <Icon name="upload" /> Unggah
          </Link>
          <Link className="btn" to="/stream">
            <Icon name="download" /> Impor
          </Link>
        </div>
      </section>

      <div className="kpi-grid">
        <Kpi
          icon="library"
          label="Total Video"
          value={kpis.totalVideos.toLocaleString('id-ID')}
          sub={`${formatBytes(kpis.originalBytes)} · ${formatDuration(kpis.totalDurationSecs)}`}
          spark={series.map((d) => d.imports)}
          sparkLabel="Impor per hari 30 hari"
        />
        <Kpi
          icon="check"
          label="Pekerjaan Selesai"
          value={num(kpis.succeeded)}
          sub={kpis.failed == null ? 'memuat statistik…' : `${kpis.failed.toLocaleString('id-ID')} gagal · sepanjang riwayat`}
          spark={series.map((d) => d.total - d.failed)}
          sparkLabel="Pekerjaan bukan gagal per hari 30 hari"
        />
        <Kpi
          icon="subtitles"
          label="Transkrip & Terjemahan"
          value={`${kpis.transcripts.toLocaleString('id-ID')} · ${kpis.translations.toLocaleString('id-ID')}`}
          sub="transkrip · terjemahan tersimpan"
          spark={series.map((d) => d.transcribe + d.translate)}
          sparkLabel="Transkripsi dan terjemahan per hari 30 hari"
        />
        <Kpi
          icon="bolt"
          label="Rata-rata Selesai"
          value={formatAvgCompletion(kpis.avgCompletionSecs)}
          sub="sejak pekerjaan dibuat (termasuk antre)"
          spark={series.map((d) => d.total)}
          sparkLabel="Total pekerjaan per hari 30 hari"
        />
      </div>

      <div className="dash-mid">
        <ActivityChart stats={stats} now={now} />
        <LiveActivity jobs={jobs} media={media} nowSecs={Math.floor(now.getTime() / 1000)} />
      </div>

      <div className="dash-bottom">
        <TopFlows stats={stats} now={now} />
        <AiEngines modules={modules} />
        <Monitoring resources={resources} />
        <Storage media={media} resources={resources} />
      </div>
    </div>
  );
}
