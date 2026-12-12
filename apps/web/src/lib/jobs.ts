import type { Job, JobKind, MediaRecord } from '../types';
import { isActiveJob } from '../types';

/** Ganti job berdasarkan id (atau tambahkan), terbaru di atas. Murni, tidak mengubah input. */
export function upsertJob(jobs: Job[], job: Job): Job[] {
  const next = jobs.some((j) => j.id === job.id) ? jobs.map((j) => (j.id === job.id ? job : j)) : [job, ...jobs];
  return next.slice().sort((a, b) => b.created_at - a.created_at || (a.id < b.id ? 1 : -1));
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
    job.kind === 'transcribe' ? 'Mentranskripsi' : job.kind === 'translate' ? 'Menerjemahkan' : job.kind === 'import_url' ? 'Mengunduh' : 'Mengonversi';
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
