import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { formatDate } from '../lib/format';
import { STATUS_LABEL } from '../lib/jobs';
import {
  CAPABILITY_LABEL,
  ERROR_CLASS_LABEL,
  KIND_LABEL_PROVIDER,
  formatAttemptDuration,
  hasRemote,
  isMockChain,
  languagesLabel,
  sortedChain,
  type ChainNode,
} from '../lib/providers';
import { activeWorkLabel, moduleChipStatus, modulePollMs, startLabel, MODULE_STATE_LABEL, type ModuleAction } from '../lib/modules';
import { moduleResourceLabel } from '../lib/resources';
import { useSystemResources } from '../hooks/useSystemResources';
import { api, ApiError } from '../services/api';
import type { JobStatus, ModuleStatus, ModulesResponse, ProviderAttempt, ProviderKind, ProvidersResponse, SystemResources, TranslationProviderInfo, TranslationStatus } from '../types';

const JOB_ORDER: JobStatus[] = ['running', 'queued', 'succeeded', 'failed', 'cancelled'];

/** Satu mata rantai: urutan, peran, health terakhir, dan kemampuan nyatanya. */
function ChainRow<P extends { id: string; name: string; kind: ProviderKind; languages: string[] }>({ node, detail }: { node: ChainNode<P>; detail: ReactNode }) {
  const p = node.provider;
  return (
    <li>
      <div className="row-main">
        <span>
          <strong>
            {node.priority}. {p.name}
          </strong>{' '}
          <code>{p.id}</code> <span className="chip">{node.role === 'primary' ? 'Utama' : 'Cadangan'}</span>{' '}
          <span className="tag">{KIND_LABEL_PROVIDER[p.kind]}</span>
        </span>
        <span className="muted">
          Diperiksa {formatDate(node.checked_at)} · batas waktu {node.timeout_secs} dtk per panggilan
        </span>
        {!node.available && node.reason && <span className="job-error">{node.reason}</span>}
        <dl className="facts">
          <div>
            <dt>Bahasa</dt>
            <dd>{languagesLabel(p.languages)}</dd>
          </div>
          {detail}
        </dl>
      </div>
      <span className="chip" data-status={node.available ? 'succeeded' : 'failed'}>
        {node.available ? 'Sehat' : 'Tidak dapat dijangkau'}
      </span>
    </li>
  );
}

function ChainSection(props: {
  title: string;
  configured: boolean;
  reason: string | null;
  retries: number;
  mock: boolean;
  remote: boolean;
  mockText: ReactNode;
  remoteText: string;
  unconfigured: ReactNode;
  children: ReactNode;
}) {
  const { title, configured, reason, retries, mock, remote, mockText, remoteText, unconfigured, children } = props;
  return (
    <section className="block" aria-label={title}>
      <h2>{title}</h2>
      {!configured ? (
        <>
          <p className="muted">{reason ?? 'Belum dikonfigurasi.'}</p>
          {unconfigured}
        </>
      ) : (
        <>
          <p className="muted">
            Dicoba menurut urutan di bawah. Provider yang tidak tersedia diulang sampai {retries} kali sebelum pindah ke cadangan; batas waktu, penolakan, dan hasil tidak valid tidak
            diulang di provider yang sama.
          </p>
          {mock && (
            <p className="alert" role="status">
              {mockText}
            </p>
          )}
          {remote && <p className="muted">{remoteText}</p>}
          <ul className="rows rows-providers">{children}</ul>
        </>
      )}
    </section>
  );
}

function TranslationChain({ status }: { status: TranslationStatus }) {
  return (
    <ChainSection
      title="Rantai terjemahan"
      configured={status.configured}
      reason={status.reason}
      retries={status.retries}
      mock={isMockChain(status.providers)}
      remote={hasRemote(status.providers)}
      mockText={
        <>
          Provider terjemahan yang aktif adalah <strong>tiruan</strong> (untuk uji coba). Hasilnya bukan terjemahan sungguhan.
        </>
      }
      remoteText="Ada provider di host lain dalam rantai ini: teks transkrip dikirim lewat jaringan bila provider itu yang dipakai."
      unconfigured={
        <p className="muted">
          Isi <code>GENVORA_TRANSLATION_PROVIDER</code> untuk satu provider, atau <code>GENVORA_TRANSLATION_PROVIDERS</code> untuk rantai terurut (mis.{' '}
          <code>hymt3,nllb</code>), di berkas <code>.env</code> lalu mulai ulang backend. Keduanya tidak boleh diisi bersamaan. Alamat dan model tiap provider diatur lewat
          variabel seperti <code>GENVORA_TRANSLATION_HYMT3_URL</code> dan <code>GENVORA_TRANSLATION_OLLAMA_MODEL</code>; lihat <code>.env.example</code>. Kunci API hanya di{' '}
          <code>.env</code> itu, tidak pernah diminta atau ditampilkan di halaman ini.
        </p>
      }
    >
      {sortedChain(status.providers).map((n) => (
        <ChainRow<TranslationProviderInfo>
          key={n.provider.id}
          node={n}
          detail={
            <>
              <div>
                <dt>Deteksi bahasa otomatis</dt>
                <dd>{n.provider.supports_auto_detect ? 'Didukung' : 'Tidak didukung'}</dd>
              </div>
              <div>
                <dt>Batch terbesar</dt>
                <dd>
                  {n.provider.max_batch_items} segmen · {n.provider.max_batch_chars} karakter
                </dd>
              </div>
            </>
          }
        />
      ))}
    </ChainSection>
  );
}


export interface ModuleConfirmation {
  id: ModuleStatus['id'];
  action: 'stop' | 'restart';
  message: string;
}

export interface ModuleLogsView {
  id: ModuleStatus['id'];
  lines: string[] | null;
  error: string | null;
  loading: boolean;
}

export interface ModulesPanelProps {
  data: ModulesResponse | null;
  error?: string | null;
  actionError?: string | null;
  busyIds?: ReadonlySet<string>;
  startAllBusy?: boolean;
  confirmation?: ModuleConfirmation | null;
  logs?: ModuleLogsView | null;
  /** Resource asli per modul (v0.14.0); kosong bila tidak terbaca. */
  resources?: SystemResources | null;
  onStartAll: () => void;
  onAction: (id: ModuleStatus['id'], action: ModuleAction) => void;
  onConfirm: () => void;
  onCancelConfirm: () => void;
  onToggleLogs: (id: ModuleStatus['id']) => void;
}

/**
 * Panel Modul & mesin. Tidak ada optimistic UI: label hanya berubah dari
 * status backend sesudah bukti proses + port + health identitas.
 */
export function ModulesPanel(props: ModulesPanelProps) {
  const { data, error, actionError, busyIds, startAllBusy, confirmation, logs, resources, onStartAll, onAction, onConfirm, onCancelConfirm, onToggleLogs } = props;
  return (
    <section className="block" aria-label="Modul dan mesin">
      <div className="block-head">
        <h2>Modul &amp; mesin</h2>
        <button className="btn" disabled={!data?.supervisor_active || startAllBusy} onClick={onStartAll}>
          Nyalakan semua
        </button>
      </div>
      <p className="muted">
        Satu perintah harian: <code>./scripts/genvora.sh</code>. <strong>Siap</strong> berarti prosesnya hidup, portnya menerima koneksi, dan health check identitasnya
        lulus. <strong>Mati</strong> berarti prosesnya sudah berhenti, portnya tidak menerima koneksi, dan health-nya gagal. Pilihan mati dari panel hanya berlaku
        selama sesi ini; perintah berikutnya menyalakan semua lagi.
      </p>
      {data && !data.supervisor_active && (
        <p className="alert" role="status">
          Supervisor tidak aktif karena aplikasi tidak dijalankan lewat satu perintah. Tutup terminal lama, lalu jalankan <code>./scripts/genvora.sh</code> agar modul
          bisa dimatikan dan dinyalakan lagi dari panel ini.
        </p>
      )}
      {error && (
        <p className="alert" role="alert">
          {error}
          {data ? ' Menampilkan status modul terakhir yang berhasil dimuat.' : ''}
        </p>
      )}
      {actionError && (
        <p className="alert" role="alert">
          {actionError}
        </p>
      )}
      {confirmation && (
        <div className="alert" role="alert">
          <p>{confirmation.message}</p>
          <div className="row-actions">
            <button className="btn" onClick={onCancelConfirm}>
              Batal
            </button>
            <button className="btn" onClick={onConfirm}>
              {confirmation.action === 'restart' ? 'Restart tetap' : 'Matikan tetap'}
            </button>
          </div>
        </div>
      )}
      {!data && !error && <p className="muted">Memuat status modul…</p>}
      {data && (
        <ul className="rows rows-providers rows-modules">
          {data.modules.map((module) => {
            const busy = busyIds?.has(module.id) ?? false;
            const transitioning = module.state === 'starting' || module.state === 'stopping';
            const active = activeWorkLabel(module);
            return (
              <li key={module.id} data-module-id={module.id}>
                <div className="row-main">
                  <span>
                    <strong>{module.name}</strong>{' '}
                    <span className="chip" data-status={moduleChipStatus(module)}>
                      {MODULE_STATE_LABEL[module.state]}
                    </span>
                  </span>
                  <span className="muted">
                    {module.detail}
                    {module.endpoint ? ` · ${module.endpoint}` : ''}
                    {module.pid ? ` · PID ${module.pid}` : ''}
                    {module.starting_for_secs !== null ? ` · menyalakan ${module.starting_for_secs} dtk` : ''}
                  </span>
                  {active && <span className="muted">{active}</span>}
                  {moduleResourceLabel(resources ?? null, module.id) && <span className="muted">{moduleResourceLabel(resources ?? null, module.id)}</span>}
                  {module.reason && <span className={module.state === 'failed' || module.state === 'conflict' ? 'job-error' : 'muted'}>{module.reason}</span>}
                  {logs?.id === module.id && (
                    <div className="module-logs">
                      {logs.loading && <p className="muted">Memuat log…</p>}
                      {logs.error && (
                        <p className="alert" role="alert">
                          {logs.error}
                        </p>
                      )}
                      {logs.lines && (logs.lines.length ? <pre>{logs.lines.join('\n')}</pre> : <p className="muted">Belum ada log untuk sesi ini.</p>)}
                    </div>
                  )}
                </div>
                <div className="row-actions">
                  {module.can_start && (
                    <button className="btn" disabled={busy || transitioning} onClick={() => onAction(module.id, 'start')}>
                      {startLabel(module)}
                    </button>
                  )}
                  {module.can_stop && (
                    <button className="btn" disabled={busy || transitioning} onClick={() => onAction(module.id, 'stop')}>
                      Matikan
                    </button>
                  )}
                  {module.can_restart && (
                    <button className="btn" disabled={busy || transitioning} onClick={() => onAction(module.id, 'restart')}>
                      Restart
                    </button>
                  )}
                  {module.control === 'managed' && (
                    <button className="btn" disabled={logs?.loading && logs.id === module.id} onClick={() => onToggleLogs(module.id)}>
                      {logs?.id === module.id ? 'Tutup log' : 'Lihat log'}
                    </button>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

export interface ProvidersViewProps {
  data: ProvidersResponse | null;
  history: ProviderAttempt[] | null;
  /** Galat memuat status (mis. backend tidak terjangkau) — beda dari belum dikonfigurasi. */
  error?: string | null;
  historyError?: string | null;
  loading?: boolean;
  onRefresh: () => void;
  modules?: ModulesPanelProps;
}

/** Halaman Provider presentasional: seluruh state datang dari props. */
export function ProvidersView({ data, history, error, historyError, loading, onRefresh, modules }: ProvidersViewProps) {
  return (
    <>
      <h1>Provider</h1>
      <p className="lead">
        Rantai terjemahan yang terkonfigurasi di backend, kesehatan terakhirnya, dan percobaan panggilan terbaru. Pilihan provider diatur di berkas <code>.env</code>, bukan
        di halaman ini.
      </p>
      <div className="tr-actions">
        <button className="btn" disabled={loading} onClick={onRefresh}>
          Periksa ulang
        </button>
        <span className="muted">Pemeriksaan kesehatan di-cache backend sekitar 5 detik, jadi memeriksa ulang dalam rentang itu bisa menampilkan hasil yang sama.</span>
      </div>
      {error && (
        <p className="alert" role="alert">
          {error}
          {data ? ' Menampilkan data terakhir yang berhasil dimuat.' : ''}
        </p>
      )}
      {modules && <ModulesPanel {...modules} />}
      {!data && !error && <p className="muted">Memuat status provider…</p>}
      {data && (
        <>
          <section className="block" aria-label="Ringkasan sistem">
            <h2>Ringkasan</h2>
            <dl className="facts">
              <div>
                <dt>Versi backend</dt>
                <dd>{data.version}</dd>
              </div>
              <div>
                <dt>Job paralel</dt>
                <dd>{data.job_concurrency}</dd>
              </div>
              <div>
                <dt>Jeda retry provider</dt>
                <dd>{data.provider_retry_backoff_ms} ms, digandakan tiap retry</dd>
              </div>
            </dl>
            <ul className="status">
              {JOB_ORDER.map((s) => (
                <li key={s} data-ok={s !== 'failed' || data.jobs.failed === 0}>
                  {STATUS_LABEL[s]}: {data.jobs[s]}
                </li>
              ))}
            </ul>
            <p className="muted">Biaya dan kuota tidak tersedia: aplikasi ini tidak mencatatnya dan backend tidak melaporkannya, jadi tidak ada angka yang ditampilkan di sini.</p>
          </section>

          <TranslationChain status={data.translation} />

          <section className="block" aria-label="Riwayat percobaan provider">
            <div className="block-head">
              <h2>Riwayat percobaan</h2>
            </div>
            <p className="muted">Satu baris per percobaan panggilan job, termasuk retry; pemeriksaan kesehatan tidak dicatat. Tanpa teks segmen, alamat, dan kunci API.</p>
            {historyError && (
              <p className="alert" role="alert">
                {historyError}
              </p>
            )}
            {history === null && !historyError ? (
              <p className="muted">Memuat riwayat…</p>
            ) : history && history.length === 0 ? (
              <p className="muted">Belum ada percobaan tercatat.</p>
            ) : (
              <ul className="rows rows-providers">
                {(history ?? []).map((a) => (
                  <li key={a.id}>
                    <div className="row-main">
                      <span>
                        {CAPABILITY_LABEL[a.capability]} · <code>{a.provider}</code> · percobaan ke-{a.attempt}
                      </span>
                      <span className="muted">
                        {formatDate(a.created_at)} · {a.succeeded} dari {a.items} item berhasil · {formatAttemptDuration(a.duration_ms)}
                      </span>
                      {a.error && <span className="job-error">{a.error}</span>}
                    </div>
                    <span className="chip" data-status={a.outcome === 'succeeded' ? 'succeeded' : 'failed'}>
                      {a.outcome === 'succeeded' ? 'Berhasil' : `Gagal${a.error_class ? ` · ${ERROR_CLASS_LABEL[a.error_class]}` : ''}`}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </>
      )}
    </>
  );
}

export function Providers() {
  const [data, setData] = useState<ProvidersResponse | null>(null);
  const [history, setHistory] = useState<ProviderAttempt[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [historyError, setHistoryError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);
  const [modules, setModules] = useState<ModulesResponse | null>(null);
  const [modulesError, setModulesError] = useState<string | null>(null);
  const [moduleActionError, setModuleActionError] = useState<string | null>(null);
  const [busyIds, setBusyIds] = useState<ReadonlySet<string>>(new Set());
  const [startAllBusy, setStartAllBusy] = useState(false);
  const [confirmation, setConfirmation] = useState<ModuleConfirmation | null>(null);
  const [moduleLogs, setModuleLogs] = useState<ModuleLogsView | null>(null);
  const { resources } = useSystemResources();

  const load = useCallback(() => setReloadKey((k) => k + 1), []);

  const loadModules = useCallback(async () => {
    try {
      const next = await api.modules();
      setModules(next);
      setModulesError(null);
    } catch (e) {
      setModulesError(e instanceof Error ? e.message : 'Status modul tidak dapat dimuat.');
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    setLoading(true);
    api
      .providers()
      .then((d) => {
        if (cancelled) return;
        setData(d);
        setError(null);
      })
      .catch((e: Error) => !cancelled && setError(e.message))
      .finally(() => !cancelled && setLoading(false));
    return () => {
      cancelled = true;
    };
  }, [reloadKey]);

  useEffect(() => {
    let cancelled = false;
    api
      .providerHistory()
      .then((h) => {
        if (cancelled) return;
        setHistory(h);
        setHistoryError(null);
      })
      .catch((e: Error) => !cancelled && setHistoryError(e.message));
    return () => {
      cancelled = true;
    };
  }, [reloadKey]);

  useEffect(() => {
    void loadModules();
  }, [loadModules, reloadKey]);

  useEffect(() => {
    const timer = window.setTimeout(() => void loadModules(), modulePollMs(modules?.modules ?? null, busyIds.size > 0 || startAllBusy));
    return () => window.clearTimeout(timer);
  }, [modules, busyIds, startAllBusy, loadModules]);

  const replaceModule = useCallback((status: ModuleStatus) => {
    setModules((current) =>
      current ? { ...current, modules: current.modules.map((m) => (m.id === status.id ? status : m)) } : current,
    );
  }, []);

  const runModuleAction = useCallback(
    async (id: ModuleStatus['id'], action: ModuleAction, confirmActive = false) => {
      setBusyIds((current) => new Set(current).add(id));
      setModuleActionError(null);
      try {
        const status =
          action === 'start'
            ? await api.moduleStart(id)
            : action === 'stop'
              ? await api.moduleStop(id, confirmActive)
              : await api.moduleRestart(id, confirmActive);
        replaceModule(status);
        setConfirmation(null);
      } catch (e) {
        if (e instanceof ApiError) {
          if (e.module) replaceModule(e.module);
          if (e.requiresConfirmation && (action === 'stop' || action === 'restart')) {
            setConfirmation({ id, action, message: e.message });
          } else {
            setModuleActionError(e.message);
          }
        } else {
          setModuleActionError(e instanceof Error ? e.message : 'Aksi modul gagal.');
        }
      } finally {
        setBusyIds((current) => {
          const next = new Set(current);
          next.delete(id);
          return next;
        });
        void loadModules();
      }
    },
    [loadModules, replaceModule],
  );

  const runStartAll = useCallback(async () => {
    setStartAllBusy(true);
    setModuleActionError(null);
    try {
      setModules(await api.modulesStartAll());
    } catch (e) {
      setModuleActionError(e instanceof Error ? e.message : 'Nyalakan semua gagal.');
    } finally {
      setStartAllBusy(false);
      void loadModules();
    }
  }, [loadModules]);

  const toggleLogs = useCallback(async (id: ModuleStatus['id']) => {
    setModuleLogs((current) => (current?.id === id ? null : { id, lines: null, error: null, loading: true }));
    // Baca keadaan terbaru lewat fungsi updater tidak cukup untuk tahu apakah
    // ini klik tutup; periksa nilai render saat ini dari closure state.
    if (moduleLogs?.id === id) return;
    try {
      const result = await api.moduleLogs(id, 50);
      setModuleLogs({ id, lines: result.lines, error: null, loading: false });
    } catch (e) {
      setModuleLogs({ id, lines: null, error: e instanceof Error ? e.message : 'Log tidak dapat dimuat.', loading: false });
    }
  }, [moduleLogs?.id]);

  return (
    <ProvidersView
      data={data}
      history={history}
      error={error}
      historyError={historyError}
      loading={loading}
      onRefresh={load}
      modules={{
        data: modules,
        error: modulesError,
        actionError: moduleActionError,
        busyIds,
        startAllBusy,
        confirmation,
        logs: moduleLogs,
        resources,
        onStartAll: () => void runStartAll(),
        onAction: (id, action) => void runModuleAction(id, action),
        onConfirm: () => {
          if (confirmation) void runModuleAction(confirmation.id, confirmation.action, true);
        },
        onCancelConfirm: () => setConfirmation(null),
        onToggleLogs: (id) => void toggleLogs(id),
      }}
    />
  );
}
