import { useCallback, useEffect, useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import { useJobs } from '../hooks/useJobs';
import { orbState } from '../lib/dashboard';
import { deleteJobConfirmation, deleteJobLabel, hostOf, importUrlOf, JOB_KINDS, JOB_PAGE_SIZE, JOB_STATUSES, jobPageQuery, KIND_LABEL, pageAfterDelete, pageInfo, progressLabel, sortJobsForQueue, STATUS_LABEL, type JobFilter } from '../lib/jobs';
import { formatDate } from '../lib/format';
import { trimRangeLabel } from '../lib/trim';
import { api } from '../services/api';
import type { JobKind, JobPage, JobStatus, MediaRecord } from '../types';

/**
 * Antrean v0.6. Halaman pertama tanpa saringan adalah daftar langsung dari
 * SSE (konteks job yang sama dengan badge dan panel, jadi tidak ada sumber
 * kebenaran kedua). Begitu saringan atau halaman berubah, yang tampil adalah
 * satu halaman riwayat dari GET /api/jobs — jujur tidak langsung, dengan
 * tombol muat ulang, alih-alih berpura-pura daftar 200 job di memori adalah
 * seluruh riwayat.
 */
export function Queue() {
  const { jobs, live, cancel, retry, remove } = useJobs();
  const [media, setMedia] = useState<MediaRecord[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState<JobFilter>({ status: '', kind: '' });
  const [page, setPage] = useState(0);
  const [history, setHistory] = useState<JobPage | null>(null);
  const [historyError, setHistoryError] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  const browsing = filter.status !== '' || filter.kind !== '' || page > 0;

  // Muat ulang juga saat job selesai: impor yang sukses baru memberi media_id (nama/tautannya
  // belum ada di daftar), dan job lain dapat mengubah rekaman, tanpa jumlah job berubah.
  const finished = jobs.filter((j) => j.status === 'succeeded').length;
  useEffect(() => {
    api.listMedia().then(setMedia).catch(() => undefined);
  }, [jobs.length, finished]);

  useEffect(() => {
    if (!browsing) {
      setHistory(null);
      setHistoryError(null);
      return;
    }
    let cancelled = false;
    setHistory(null);
    api
      .listJobPage(jobPageQuery(filter, page))
      .then((h) => {
        if (cancelled) return;
        setHistory(h);
        setHistoryError(null);
      })
      .catch((e: Error) => !cancelled && setHistoryError(e.message));
    return () => {
      cancelled = true;
    };
  }, [browsing, filter, page, reloadKey]);

  const orb = orbState(jobs, live, Math.floor(Date.now() / 1000));
  const names = useMemo(() => new Map(media.map((m) => [m.id, m.display_name])), [media]);
  const liveJobs = useMemo(() => sortJobsForQueue(jobs), [jobs]);
  const shown = browsing ? (history?.items ?? []) : liveJobs.slice(0, JOB_PAGE_SIZE);
  const info = browsing && history ? pageInfo(history.total, history.limit, history.offset, history.items.length) : null;
  // Konteks memuat 200 job pertama backend, jadi lebih dari satu halaman di
  // sana berarti riwayatnya memang lebih panjang.
  const hasNext = browsing ? !!info?.hasNext : liveJobs.length > JOB_PAGE_SIZE;

  const changeFilter = (next: JobFilter) => {
    setFilter(next);
    setPage(0);
  };
  const refreshHistory = useCallback(() => setReloadKey((k) => k + 1), []);
  const run = (fn: () => Promise<void>) =>
    fn()
      .then(() => {
        setError(null);
        if (browsing) refreshHistory(); // halaman query tidak ikut SSE
      })
      .catch((e: Error) => setError(e.message));
  const runDelete = async (job: (typeof shown)[number]) => {
    const id = job.id;
    setBusyId(id);
    try {
      await remove(id, job.status); // baris hanya hilang sesudah backend mengonfirmasi
      setError(null);
      setConfirmDeleteId(null);
      if (browsing) {
        const nextPage = pageAfterDelete(page, history?.items.length ?? 0);
        if (nextPage !== page) setPage(nextPage);
        else refreshHistory();
      }
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusyId(null);
    }
  };

  return (
    <>
      <h1>Antrean</h1>
      <p className="lead">
        Pekerjaan latar belakang: potong video, impor dari tautan, penyiapan pemutaran (konversi format), transkripsi, dan terjemahan.
        <span className="live" data-live={live}>
          {live ? 'Terhubung langsung' : 'Menyambung ulang…'}
        </span>
      </p>

      <div className="queue-status" role="status">
        <p>
          <strong>{live ? 'Status pekerjaan' : 'Menyambung ulang…'}</strong>
          <span className="muted">{orb.label}</span>
          <span className="muted">
            {jobs.filter((j) => j.status === 'running').length} berjalan · {jobs.filter((j) => j.status === 'queued').length} antre
          </span>
        </p>
      </div>

      <div className="queue-filters">
        <label htmlFor="queue-status">Status</label>
        <select id="queue-status" value={filter.status} onChange={(e) => changeFilter({ ...filter, status: e.target.value as JobStatus | '' })}>
          <option value="">Semua status</option>
          {JOB_STATUSES.map((s) => (
            <option key={s} value={s}>
              {STATUS_LABEL[s]}
            </option>
          ))}
        </select>
        <label htmlFor="queue-kind">Jenis</label>
        <select id="queue-kind" value={filter.kind} onChange={(e) => changeFilter({ ...filter, kind: e.target.value as JobKind | '' })}>
          <option value="">Semua jenis</option>
          {JOB_KINDS.map((k) => (
            <option key={k} value={k}>
              {KIND_LABEL[k]}
            </option>
          ))}
        </select>
        {browsing && (
          <button
            className="btn"
            onClick={() => {
              setFilter({ status: '', kind: '' });
              setPage(0);
            }}
          >
            Kembali ke daftar langsung
          </button>
        )}
      </div>
      <p className="muted">
        {browsing
          ? 'Halaman riwayat dari server; tidak diperbarui langsung. Urutannya: berjalan, antre terlama, lalu selesai terbaru.'
          : `${JOB_PAGE_SIZE} pekerjaan pertama, diperbarui langsung. Saring atau buka halaman berikutnya untuk riwayat lengkap.`}
      </p>

      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      {historyError && (
        <p className="alert" role="alert">
          {historyError}
        </p>
      )}
      {browsing && !history && !historyError ? (
        <p className="muted">Memuat riwayat…</p>
      ) : shown.length === 0 ? (
        <p className="muted">{browsing ? 'Tidak ada pekerjaan yang cocok dengan saringan ini di halaman ini.' : 'Belum ada pekerjaan.'}</p>
      ) : (
        <ul className="rows rows-jobs">
          {shown.map((j) => {
            const pct = Math.round(j.progress * 100);
            return (
              <li key={j.id}>
                <div className="row-main">
                  {j.media_id && names.has(j.media_id) ? (
                    <Link to={`/watch/${j.media_id}`} className="truncate">
                      {names.get(j.media_id)}
                    </Link>
                  ) : j.kind === 'trim_video' && typeof j.params?.source_name === 'string' ? (
                    <span className="truncate">{j.params.source_name}</span>
                  ) : j.kind === 'import_cloud' ? (
                    <span className="truncate">Cloud</span>
                  ) : j.kind === 'import_url' ? (
                    <span className="truncate">{hostOf(importUrlOf(j)) || 'Tautan'}</span>
                  ) : (
                    <span className="truncate muted">Media dihapus</span>
                  )}
                  <span className="muted">
                    {KIND_LABEL[j.kind]}
                    {j.kind === 'trim_video' && typeof j.params?.start_ms === 'number' && typeof j.params?.end_ms === 'number'
                      ? ` · ${trimRangeLabel(j.params.start_ms, j.params.end_ms)}`
                      : ''}{' '}
                    · {formatDate(j.created_at)}
                    {j.attempts > 1 ? ` · percobaan ke-${j.attempts}` : ''}
                  </span>
                  {j.status === 'failed' && j.error && <span className="job-error">{j.error}</span>}
                  {j.status === 'running' && (
                    <div className="bar" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
                      <i style={{ width: `${pct}%` }} />
                    </div>
                  )}
                </div>
                <span className="chip" data-status={j.status}>
                  {progressLabel(j)}
                </span>
                {(j.status === 'queued' || j.status === 'running') && (
                  <button className="btn" disabled={busyId === j.id} onClick={() => run(() => cancel(j.id))}>
                    Batalkan
                  </button>
                )}
                {(j.status === 'failed' || j.status === 'cancelled') && (
                  <button className="btn" disabled={busyId === j.id} onClick={() => run(() => retry(j.id))}>
                    Ulangi
                  </button>
                )}
                {confirmDeleteId === j.id ? (
                  <>
                    <span className="muted">{deleteJobConfirmation(j)}</span>
                    <button className="btn" disabled={busyId === j.id} onClick={() => void runDelete(j)}>
                      {busyId === j.id ? 'Menghapus…' : 'Ya, hapus'}
                    </button>
                    <button className="btn" disabled={busyId === j.id} onClick={() => setConfirmDeleteId(null)}>
                      Batal
                    </button>
                  </>
                ) : (
                  <button className="btn" disabled={busyId === j.id} onClick={() => setConfirmDeleteId(j.id)}>
                    {deleteJobLabel(j)}
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}

      {(browsing || hasNext) && (
        <div className="tr-actions">
          <button className="btn" disabled={page === 0} onClick={() => setPage((p) => Math.max(0, p - 1))}>
            Sebelumnya
          </button>
          <span className="muted">
            {info && history
              ? `Halaman ${info.page} dari ${info.pages} · ${info.from}–${info.to} dari ${history.total} pekerjaan`
              : `Halaman ${page + 1}`}
          </span>
          <button className="btn" disabled={!hasNext} onClick={() => setPage((p) => p + 1)}>
            Berikutnya
          </button>
          {browsing && (
            <button className="btn" onClick={refreshHistory}>
              Muat ulang halaman
            </button>
          )}
        </div>
      )}
    </>
  );
}
