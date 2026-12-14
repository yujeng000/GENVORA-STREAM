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
  voicesLabel,
  type ChainNode,
} from '../lib/providers';
import { api } from '../services/api';
import type { JobStatus, ProviderAttempt, ProviderKind, ProvidersResponse, TranslationProviderInfo, TranslationStatus, TtsProviderInfo, TtsStatus } from '../types';

export type CapabilityFilter = ProviderAttempt['capability'] | '';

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
  extra?: ReactNode;
  children: ReactNode;
}) {
  const { title, configured, reason, retries, mock, remote, mockText, remoteText, unconfigured, extra, children } = props;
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
            diulang di provider yang sama.{extra}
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

function TtsChain({ status }: { status: TtsStatus }) {
  return (
    <ChainSection
      title="Rantai TTS (dubbing)"
      configured={status.configured}
      reason={status.reason}
      retries={status.retries}
      mock={isMockChain(status.providers)}
      remote={hasRemote(status.providers)}
      mockText={
        <>
          Provider TTS <strong>tiruan</strong> (untuk uji coba): audio dubbing yang dihasilkan adalah <strong>nada tiruan, bukan suara</strong>.
        </>
      }
      remoteText="Ada provider di host lain dalam rantai ini: teks terjemahan dikirim lewat jaringan bila provider itu yang dipakai."
      extra={status.default_voice ? ` Suara bawaan: ${status.default_voice}.` : ' Suara bawaan tidak diisi, jadi bawaan provider yang dipakai.'}
      unconfigured={
        <p className="muted">
          Isi <code>GENVORA_TTS_PROVIDER</code> untuk satu provider, atau <code>GENVORA_TTS_PROVIDERS</code> untuk rantai terurut (mis. <code>local,local2</code>), di berkas{' '}
          <code>.env</code> lalu mulai ulang backend. Keduanya tidak boleh diisi bersamaan. Worker-nya diatur lewat <code>GENVORA_TTS_URL</code>, atau{' '}
          <code>GENVORA_TTS_LOCAL_URL</code> dan <code>GENVORA_TTS_LOCAL2_URL</code> untuk rantai, dan suara bawaan lewat <code>GENVORA_TTS_VOICE</code>; lihat{' '}
          <code>.env.example</code>. Kunci API hanya di <code>.env</code> itu, tidak pernah diminta atau ditampilkan di halaman ini.
        </p>
      }
    >
      {sortedChain(status.providers).map((n) => (
        <ChainRow<TtsProviderInfo>
          key={n.provider.id}
          node={n}
          detail={
            <div>
              <dt>Suara</dt>
              <dd>{voicesLabel(n.provider.voices)}</dd>
            </div>
          }
        />
      ))}
    </ChainSection>
  );
}

export interface ProvidersViewProps {
  data: ProvidersResponse | null;
  history: ProviderAttempt[] | null;
  capability: CapabilityFilter;
  /** Galat memuat status (mis. backend tidak terjangkau) — beda dari belum dikonfigurasi. */
  error?: string | null;
  historyError?: string | null;
  loading?: boolean;
  onCapability: (c: CapabilityFilter) => void;
  onRefresh: () => void;
}

/** Halaman Provider presentasional: seluruh state datang dari props. */
export function ProvidersView({ data, history, capability, error, historyError, loading, onCapability, onRefresh }: ProvidersViewProps) {
  return (
    <>
      <h1>Provider</h1>
      <p className="lead">
        Rantai terjemahan dan TTS yang terkonfigurasi di backend, kesehatan terakhirnya, dan percobaan panggilan terbaru. Pilihan provider diatur di berkas <code>.env</code>, bukan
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
          <TtsChain status={data.tts} />

          <section className="block" aria-label="Riwayat percobaan provider">
            <div className="block-head">
              <h2>Riwayat percobaan</h2>
              <span className="tp-actions">
                <label htmlFor="history-capability">Jenis</label>
                <select id="history-capability" value={capability} onChange={(e) => onCapability(e.target.value as CapabilityFilter)}>
                  <option value="">Semua</option>
                  <option value="translation">Terjemahan</option>
                  <option value="tts">TTS</option>
                </select>
              </span>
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
              <p className="muted">Belum ada percobaan tercatat{capability ? ` untuk ${CAPABILITY_LABEL[capability]}` : ''}.</p>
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
  const [capability, setCapability] = useState<CapabilityFilter>('');
  const [error, setError] = useState<string | null>(null);
  const [historyError, setHistoryError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);

  const load = useCallback(() => setReloadKey((k) => k + 1), []);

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
      .providerHistory(capability)
      .then((h) => {
        if (cancelled) return;
        setHistory(h);
        setHistoryError(null);
      })
      .catch((e: Error) => !cancelled && setHistoryError(e.message));
    return () => {
      cancelled = true;
    };
  }, [capability, reloadKey]);

  return (
    <ProvidersView
      data={data}
      history={history}
      capability={capability}
      error={error}
      historyError={historyError}
      loading={loading}
      onCapability={setCapability}
      onRefresh={load}
    />
  );
}
