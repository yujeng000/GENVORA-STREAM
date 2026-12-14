import { createContext, ReactNode, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { activeCount, latestJobFor, mergeJobList, upsertJob } from '../lib/jobs';
import { api } from '../services/api';
import type { Job, JobKind } from '../types';

interface Ctx {
  jobs: Job[];
  active: number;
  live: boolean;
  /** `target` menyaring `params.target` (dipakai panel dubbing agar bahasa lain tidak menimpanya). */
  jobFor: (mediaId: string, kind?: JobKind, target?: string) => Job | undefined;
  prepare: (mediaId: string) => Promise<void>;
  transcribe: (mediaId: string, language: string | null) => Promise<void>;
  /** Memulai impor dari tautan; mengembalikan job-nya agar progres bisa diikuti. */
  importUrl: (url: string) => Promise<Job>;
  /** Membuat job dubbing dan menerapkan Job dari responsnya langsung (tidak menunggu SSE). */
  dub: (mediaId: string, voice: string | null) => Promise<void>;
  cancel: (jobId: string) => Promise<void>;
  retry: (jobId: string) => Promise<void>;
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

  useEffect(() => {
    let closed = false;
    const load = () => {
      const start = touchSeq.current;
      return api
        .listJobs()
        .then((j) => {
          if (closed) return;
          const liveIds = new Set([...touched.current].filter(([, n]) => n > start).map(([id]) => id));
          setJobs((cur) => mergeJobList(j, cur, liveIds));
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
        touch(job.id);
        setJobs((cur) => upsertJob(cur, job));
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
  }, [touch]);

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
  const dub = useCallback((id: string, voice: string | null) => api.dub(id, voice).then(apply), [apply]);
  const cancel = useCallback((id: string) => api.cancelJob(id).then(apply), [apply]);
  const retry = useCallback((id: string) => api.retryJob(id).then(apply), [apply]);

  const value = useMemo<Ctx>(
    () => ({ jobs, active: activeCount(jobs), live, jobFor: (m, k, t) => latestJobFor(jobs, m, k, t), prepare, transcribe, importUrl, dub, cancel, retry }),
    [jobs, live, prepare, transcribe, importUrl, dub, cancel, retry],
  );
  return <JobsContext.Provider value={value}>{children}</JobsContext.Provider>;
}

export function useJobs(): Ctx {
  const c = useContext(JobsContext);
  if (!c) throw new Error('useJobs harus dipakai di dalam JobsProvider');
  return c;
}
