import type { Job, JobKind, JobStatus, MediaRecord } from '../types';
import { isActiveJob } from '../types';

/**
 * Ganti job berdasarkan id (atau tambahkan), terbaru di atas. Murni, tidak mengubah input.
 *
 * Snapshot basi diabaikan: respons HTTP (mis. cancel yang masih "running") dapat
 * tiba sesudah event SSE terminal untuk job yang sama, dan `updated_at` hanya
 * beresolusi detik sehingga tidak bisa membedakannya. Yang membedakan adalah
 * siklus jobnya: attempts tidak pernah turun, dan sesudah terminal job hanya
 * bisa kembali "queued" (retry) atau "running" dengan attempts yang naik.
 */
export function upsertJob(jobs: Job[], job: Job): Job[] {
  const cur = jobs.find((j) => j.id === job.id);
  if (cur && (job.attempts < cur.attempts || (!isActiveJob(cur) && job.status === 'running' && job.attempts === cur.attempts))) {
    return jobs;
  }
  const next = cur ? jobs.map((j) => (j.id === job.id ? job : j)) : [job, ...jobs];
  return next.slice().sort((a, b) => b.created_at - a.created_at || (a.id < b.id ? 1 : -1));
}

/**
 * Gabung snapshot daftar job dari HTTP dengan keadaan langsung saat respons
 * tiba. Snapshot dapat diambil server sebelum event SSE terminal tetapi
 * tiba sesudahnya; mengganti seluruh daftar akan menghidupkan lagi job yang
 * sudah gagal/selesai dan tidak ada event berikutnya yang memperbaikinya
 * (ditemukan E2E v0.9 langkah 21). Job yang tersentuh SSE/respons aksi
 * selama permintaan berjalan (`liveIds`) mempertahankan versi langsungnya,
 * termasuk yang belum ada di snapshot; sisanya mengikuti server.
 */
export function mergeJobList(
  fetched: Job[],
  current: Job[],
  liveIds: ReadonlySet<string>,
  deletedIds: ReadonlySet<string> = new Set(),
): Job[] {
  const live = new Map(current.filter((j) => liveIds.has(j.id) && !deletedIds.has(j.id)).map((j) => [j.id, j]));
  const merged = fetched.filter((j) => !deletedIds.has(j.id)).map((j) => live.get(j.id) ?? j);
  for (const j of live.values()) if (!fetched.some((f) => f.id === j.id)) merged.push(j);
  return merged.sort((a, b) => b.created_at - a.created_at || (a.id < b.id ? 1 : -1));
}

/** Hapus satu job dari daftar langsung; input tidak diubah. */
export function removeJob(jobs: Job[], id: string): Job[] {
  return jobs.filter((j) => j.id !== id);
}

export const isTerminalJob = (job: Job): boolean => job.status === 'succeeded' || job.status === 'failed' || job.status === 'cancelled';

/** Label hapus Antrean per status (digabung v0.14.0); video Pustaka tidak ikut dihapus. */
export function deleteJobLabel(job: Job): string {
  return isTerminalJob(job) ? 'Hapus riwayat' : 'Batalkan & hapus';
}

export function deleteJobConfirmation(job: Job): string {
  if (job.kind === 'trim_video' && !isTerminalJob(job)) {
    return 'Batalkan pemotongan ini dan hapus dari Antrean? Video asli tetap tersimpan.';
  }
  return isTerminalJob(job)
    ? 'Hapus pekerjaan ini dari Antrean? Video di Pustaka tidak ikut dihapus.'
    : 'Batalkan pekerjaan ini dan hapus dari Antrean? Video di Pustaka tidak ikut dihapus.';
}

/** Halaman riwayat sesudah satu item dihapus; mundur bila item terakhir halaman hilang. */
export function pageAfterDelete(page: number, itemsOnPage: number): number {
  return page > 0 && itemsOnPage <= 1 ? page - 1 : page;
}

/** Job terbaru untuk satu media (opsional: hanya jenis tertentu). */
export function latestJobFor(jobs: Job[], mediaId: string, kind?: JobKind): Job | undefined {
  return jobs
    .filter((j) => j.media_id === mediaId && (!kind || j.kind === kind))
    .sort((a, b) => b.created_at - a.created_at || b.updated_at - a.updated_at)[0];
}

export const activeCount = (jobs: Job[]): number => jobs.filter(isActiveJob).length;

export const KIND_LABEL: Record<JobKind, string> = {
  prepare_playback: 'Penyiapan pemutaran',
  transcribe: 'Transkripsi',
  import_url: 'Impor dari tautan',
  translate: 'Terjemahan',
  import_cloud: 'Impor dari cloud',
  trim_video: 'Potong video',
};

/** Nama host dari URL (untuk ditampilkan); kosong bila tidak valid. */
export function hostOf(url: string | null | undefined): string {
  if (!url) return '';
  try {
    return new URL(url).host;
  } catch {
    return '';
  }
}

/** URL sumber pada job impor. */
export const importUrlOf = (job: Job): string => (typeof job.params?.url === 'string' ? job.params.url : '');

export function progressLabel(job: Job): string {
  const verb =
    job.kind === 'transcribe' ? 'Mentranskripsi' : job.kind === 'import_url' || job.kind === 'import_cloud' ? 'Mengunduh' : job.kind === 'translate' ? 'Menerjemahkan' : job.kind === 'trim_video' ? 'Memotong' : 'Mengonversi';
  switch (job.status) {
    case 'queued':
      return 'Menunggu antrean';
    case 'running':
      return `${verb} ${Math.round(job.progress * 100)}%`;
    case 'succeeded':
      return 'Selesai';
    case 'failed':
      return 'Gagal';
    case 'cancelled':
      return 'Dibatalkan';
  }
}

/** Rekaman perlu dimuat ulang karena konversi baru selesai. */
export function needsRefresh(rec: MediaRecord | null, job: Job | undefined): boolean {
  return !!rec && !!job && job.status === 'succeeded' && rec.playback_file === null && !rec.browser_playable;
}

/** Rekaman perlu dimuat ulang karena transkripsi baru selesai. */
export function needsTranscriptRefresh(rec: MediaRecord | null, job: Job | undefined): boolean {
  return !!rec && !!job && job.status === 'succeeded' && rec.transcript === null;
}

export const STATUS_LABEL: Record<JobStatus, string> = {
  queued: 'Menunggu antrean',
  running: 'Berjalan',
  succeeded: 'Selesai',
  failed: 'Gagal',
  cancelled: 'Dibatalkan',
};

export const JOB_STATUSES = Object.keys(STATUS_LABEL) as JobStatus[];
export const JOB_KINDS = Object.keys(KIND_LABEL) as JobKind[];

/** Satu halaman Antrean; halaman pertama tanpa saringan tetap langsung dari SSE. */
export const JOB_PAGE_SIZE = 25;

/**
 * Urutan yang sama dengan GET /api/jobs backend: berjalan, lalu antre terlama,
 * baru selesai terbaru. Daftar langsung dari SSE diurutkan begini juga, agar
 * halaman pertama langsung dan halaman query berikutnya tidak saling tumpang
 * tindih secara acak. (Backend memecah seri dengan rowid, yang tidak dikirim;
 * di sini id, jadi job sedetik yang sama bisa bertukar tempat.)
 */
export function sortJobsForQueue(jobs: Job[]): Job[] {
  const rank = (j: Job) => (j.status === 'running' ? 0 : j.status === 'queued' ? 1 : 2);
  return jobs.slice().sort((a, b) => {
    if (rank(a) !== rank(b)) return rank(a) - rank(b);
    const active = rank(a) < 2;
    const byTime = active ? a.created_at - b.created_at : b.created_at - a.created_at;
    return byTime || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
  });
}

export interface JobFilter {
  status: JobStatus | '';
  kind: JobKind | '';
}

/** Query GET /api/jobs untuk satu halaman riwayat (saringan kosong tidak dikirim). */
export function jobPageQuery(filter: JobFilter, page: number, limit: number = JOB_PAGE_SIZE): string {
  const q = new URLSearchParams({ limit: String(limit), offset: String(Math.max(0, page) * limit) });
  if (filter.status) q.set('status', filter.status);
  if (filter.kind) q.set('kind', filter.kind);
  return q.toString();
}

export interface PageInfo {
  /** Halaman sekarang, mulai 1 untuk ditampilkan. */
  page: number;
  pages: number;
  hasPrev: boolean;
  hasNext: boolean;
  /** Rentang item yang tampil (mulai 1); 0 bila kosong. */
  from: number;
  to: number;
}

/** Hitungan halaman dari total backend; total 0 tetap satu halaman kosong. */
export function pageInfo(total: number, limit: number, offset: number, shown: number): PageInfo {
  const size = Math.max(1, limit);
  return {
    page: Math.floor(Math.max(0, offset) / size) + 1,
    pages: Math.max(1, Math.ceil(total / size)),
    hasPrev: offset > 0,
    hasNext: offset + size < total,
    from: shown === 0 ? 0 : offset + 1,
    to: offset + shown,
  };
}
