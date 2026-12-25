import { createContext, ReactNode, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { activeCount, latestJobFor, mergeJobList, removeJob, upsertJob } from '../lib/jobs';
import { api, ApiError } from '../services/api';
import type { Job, JobKind } from '../types';

interface Ctx {
  jobs: Job[];
  active: number;
  live: boolean;
  jobFor: (mediaId: string, kind?: JobKind) => Job | undefined;
  prepare: (mediaId: string) => Promise<void>;
  transcribe: (mediaId: string, language: string | null) => Promise<void>;
  /** Memulai impor dari tautan; mengembalikan job-nya agar progres bisa diikuti. */
  importUrl: (url: string) => Promise<Job>;
  cancel: (jobId: string) => Promise<void>;
  retry: (jobId: string) => Promise<void>;
  remove: (jobId: string, expectedStatus?: Job['status']) => Promise<void>;
}

const JobsContext = createContext<Ctx | null>(null);

/** Memuat daftar job dan mengikuti perubahannya lewat Server-Sent Events (/api/events). */
export function JobsProvider({ children }: { children: ReactNode }) {
  const [jobs, setJobs] = useState<Job[]>([]);
  const [live, setLive] = useState(false);
  // Urutan job yang tersentuh SSE/aksi, agar snapshot daftar yang basi tidak
  // menimpa event yang tiba selama permintaan berjalan (lihat mergeJobList).
  const touched = useRef(new Map<string, number>());
  const touchSeq = useRef(0);
  const touch = useCallback((id: string) => touched.current.set(id, ++touchSeq.current), []);
  // Job yang sudah dihapus selama sesi ini: snapshot HTTP/event basi tidak
  // boleh menghidupkannya lagi. Id job tidak pernah dipakai ulang.
  const deleted = useRef(new Set<string>());
  const markDeleted = useCallback(
    (id: string) => {
      deleted.current.add(id);
      touch(id);
      setJobs((cur) => removeJob(cur, id));
    },
    [touch],
  );

  useEffect(() => {
    let closed = false;
    const load = () => {
      const start = touchSeq.current;
      return api
        .listJobs()
        .then((j) => {
          if (closed) return;
          const liveIds = new Set([...touched.current].filter(([, n]) => n > start).map(([id]) => id));
          setJobs((cur) => mergeJobList(j, cur, liveIds, deleted.current));
        })
        .catch(() => undefined);
    };
    load();
    const es = new EventSource('/api/events');
    es.onopen = () => {
      setLive(true);
      load(); // sinkron ulang setelah (re)connect agar tidak ada event yang terlewat
    };
    es.onerror = () => setLive(false); // EventSource menyambung ulang sendiri
    es.addEventListener('job', (e) => {
      try {
        const job = JSON.parse((e as MessageEvent).data) as Job;
        if (deleted.current.has(job.id)) return;
        touch(job.id);
        setJobs((cur) => upsertJob(cur, job));
      } catch {
        /* abaikan event rusak */
      }
    });
    es.addEventListener('job_deleted', (e) => {
      try {
        const { id } = JSON.parse((e as MessageEvent).data) as { id?: string };
        if (id) markDeleted(id);
      } catch {
        /* abaikan event rusak */
      }
    });
    // Backend mengirim `resync` ({skipped}) bila klien ini tertinggal dari
    // siaran SSE: daftar di sini tidak lagi lengkap, jadi ambil ulang seluruhnya
    // alih-alih menebak event yang hilang.
    es.addEventListener('resync', () => load());
    return () => {
      closed = true;
      es.close();
    };
  }, [touch, markDeleted]);

  const apply = useCallback(
    (j: Job) => {
      touch(j.id);
      setJobs((cur) => upsertJob(cur, j));
    },
    [touch],
  );
  const prepare = useCallback((id: string) => api.prepareMedia(id).then(apply), [apply]);
  const transcribe = useCallback((id: string, language: string | null) => api.transcribe(id, language).then(apply), [apply]);
  const importUrl = useCallback(
    (url: string) =>
      api.importSource(url, true).then((j) => {
        apply(j);
        return j;
      }),
    [apply],
  );
  const cancel = useCallback((id: string) => api.cancelJob(id).then(apply), [apply]);
  const retry = useCallback((id: string) => api.retryJob(id).then(apply), [apply]);
  const remove = useCallback(
    async (id: string, expectedStatus?: Job['status']) => {
      try {
        await api.deleteJob(id, expectedStatus);
      } catch (e) {
        // Delete ganda: baris sudah hilang di server, jadi perlakukan sama
        // seperti sukses dan bersihkan konteks lokal; error lain diteruskan.
        if (!(e instanceof ApiError && e.status === 404)) throw e;
      }
      markDeleted(id);
    },
    [markDeleted],
  );

  const value = useMemo<Ctx>(
    () => ({ jobs, active: activeCount(jobs), live, jobFor: (m, k) => latestJobFor(jobs, m, k), prepare, transcribe, importUrl, cancel, retry, remove }),
    [jobs, live, prepare, transcribe, importUrl, cancel, retry, remove],
  );
  return <JobsContext.Provider value={value}>{children}</JobsContext.Provider>;
}

export function useJobs(): Ctx {
  const c = useContext(JobsContext);
  if (!c) throw new Error('useJobs harus dipakai di dalam JobsProvider');
  return c;
}
