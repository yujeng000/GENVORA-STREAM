import type { Job, MediaRecord } from '../types';
import { isActiveJob } from '../types';
import { hostOf, importUrlOf, KIND_LABEL, progressLabel } from './jobs';

/**
 * Logika murni Beranda v0.9: job yang menggerakkan orb, aktivitas terbaru,
 * ringkasan media, dan pencarian header. Semua angka berasal dari data API
 * yang sudah ada (health, daftar media, job/SSE); tidak ada metrik host,
 * persen penyimpanan, ETA, atau thumbnail yang dikarang di sini.
 */

/** Berapa lama orb menunjukkan hasil terminal terakhir sebelum kembali siap. */
export const TERMINAL_WINDOW_SECS = 60;

export type OrbPhase = 'idle' | 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled';

export interface OrbState {
  phase: OrbPhase;
  /** Job yang menjadi sumber keadaan; null saat siap. */
  job: Job | null;
  /** Koneksi SSE langsung; putus hanya meredupkan, data job terakhir tetap dipakai. */
  live: boolean;
  /** Persen backend apa adanya (0–100) hanya untuk job berjalan, selain itu null. */
  percent: number | null;
  /** Teks pendamping wajib: warna dan ikon tidak pernah menjadi penanda tunggal. */
  label: string;
}

const byOldest = (a: Job, b: Job) => a.created_at - b.created_at || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);

/** Job aktif yang ditampilkan panel Proses Aktif: berjalan tertua, lalu antre tertua. */
export function activeJob(jobs: Job[]): Job | null {
  return jobs.filter((j) => j.status === 'running').sort(byOldest)[0] ?? jobs.filter((j) => j.status === 'queued').sort(byOldest)[0] ?? null;
}

/**
 * Job fokus orb: aktif seperti `activeJob`; bila tidak ada, job terminal
 * terakhir hanya selama jendela singkat sesudah `updated_at`, lalu siap.
 * `nowSecs` diterima sebagai argumen agar batas jendelanya dapat diuji.
 */
export function focusJob(jobs: Job[], nowSecs: number): Job | null {
  const active = activeJob(jobs);
  if (active) return active;
  const terminal = jobs
    .filter((j) => !isActiveJob(j))
    .sort((a, b) => b.updated_at - a.updated_at || b.created_at - a.created_at || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))[0];
  if (!terminal) return null;
  // Jam browser yang sedikit tertinggal dari backend tidak boleh menyembunyikan
  // hasil yang baru saja selesai, jadi hanya kedaluwarsa ke depan yang dihitung.
  return nowSecs - terminal.updated_at <= TERMINAL_WINDOW_SECS ? terminal : null;
}

/** Persen gambar dari progres backend: dibulatkan seperti label lama, dibatasi 0–100. */
export function jobPercent(job: Job): number {
  return Math.min(100, Math.max(0, Math.round(job.progress * 100)));
}

export function orbState(jobs: Job[], live: boolean, nowSecs: number): OrbState {
  const job = focusJob(jobs, nowSecs);
  if (!job) return { phase: 'idle', job: null, live, percent: null, label: live ? 'Siap' : 'Menyambung ulang…' };
  const label = !live
    ? 'Menyambung ulang…'
    : job.status === 'running'
      ? progressLabel(job)
      : `${KIND_LABEL[job.kind]} · ${progressLabel(job)}`;
  return { phase: job.status, job, live, percent: job.status === 'running' ? jobPercent(job) : null, label };
}

/**
 * Nama subjek job yang jujur: nama media bila masih ada, host saja untuk
 * impor (URL penuh dan judul karangan tidak ditampilkan), atau media dihapus.
 * Daftar media yang belum selesai dimuat (`null`) dinyatakan sebagai memuat,
 * bukan sebagai media yang sudah dihapus.
 */
export function jobSubject(job: Job, media: MediaRecord[] | null): string {
  const rec = job.media_id ? media?.find((m) => m.id === job.media_id) : undefined;
  if (rec) return rec.display_name;
  if (job.kind === 'import_url' && !job.media_id) return hostOf(importUrlOf(job)) || 'Tautan';
  if (job.kind === 'import_cloud' && !job.media_id) return 'Cloud';
  if (job.kind === 'trim_video' && typeof job.params?.source_name === 'string') return job.params.source_name;
  if (media === null) return 'Memuat media…';
  if (job.kind === 'import_url') return hostOf(importUrlOf(job)) || 'Tautan';
  if (job.kind === 'import_cloud') return 'Cloud';
  return 'Media dihapus';
}

/** Job yang mewakili satu media di Aktivitas Terbaru: aktif lebih dulu, lalu yang terakhir berubah. */
export function activityJob(jobs: Job[], mediaId: string): Job | undefined {
  const own = jobs.filter((j) => j.media_id === mediaId);
  return activeJob(own) ?? own.sort((a, b) => b.updated_at - a.updated_at || b.created_at - a.created_at)[0];
}

export interface ActivityItem {
  media: MediaRecord;
  job: Job | undefined;
}

/** Media terbaru (urut waktu dibuat, dinyatakan eksplisit) beserta job wakilnya. */
export function recentActivity(media: MediaRecord[], jobs: Job[], limit = 5): ActivityItem[] {
  return media
    .slice()
    .sort((a, b) => b.created_at - a.created_at || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))
    .slice(0, limit)
    .map((m) => ({ media: m, job: activityJob(jobs, m.id) }));
}

/**
 * Baris status satu media dari ringkasan nyata. Job aktif/gagal disebut apa
 * adanya; selain itu hasil yang sudah ada (transkrip/terjemahan),
 * atau kesiapan putar file-nya.
 */
export function mediaStatusLabel(media: MediaRecord, job: Job | undefined): string {
  if (job && isActiveJob(job)) return `${KIND_LABEL[job.kind]} · ${progressLabel(job)}`;
  const parts: string[] = [];
  if (media.transcript) parts.push(`Transkrip ${media.transcript.language}`);
  for (const t of media.translations) parts.push(`Terjemahan ${t.target_language}`);
  if (parts.length > 0) return parts.join(' · ');
  if (job?.status === 'failed') return `${KIND_LABEL[job.kind]} · Gagal`;
  if (job?.status === 'cancelled') return `${KIND_LABEL[job.kind]} · Dibatalkan`;
  return media.browser_playable || media.playback_file !== null ? 'Siap diputar' : 'Perlu penyiapan pemutaran';
}

export interface MediaSummary {
  count: number;
  /** Jumlah `size_bytes` file asli saja — bukan pemakaian disk atau ruang bebas. */
  originalBytes: number;
}

export function mediaSummary(media: MediaRecord[]): MediaSummary {
  return { count: media.length, originalBytes: media.reduce((sum, m) => sum + m.size_bytes, 0) };
}

/* ---------- pencarian header (rute nyata + judul media API) ---------- */

export interface SearchResult {
  id: string;
  label: string;
  hint: string;
  to: string;
  kind: 'page' | 'video';
}

interface PageEntry extends SearchResult {
  kind: 'page';
  keywords: string;
}

/**
 * Halaman dan fitur yang benar-benar ada. Terjemahan selalu per
 * video, jadi tujuannya Pustaka dan petunjuknya menyatakannya; tidak ada
 * rute kosong atau halaman yang tidak dimiliki aplikasi.
 */
export const SEARCH_PAGES: PageEntry[] = [
  { id: 'page-home', label: 'Beranda', hint: 'Status sistem dan proses aktif', to: '/', kind: 'page', keywords: 'dashboard utama status orb proses aktif' },
  { id: 'page-stream', label: 'Streaming online', hint: 'Putar atau impor dari tautan video', to: '/stream', kind: 'page', keywords: 'stream tautan url link hls relay impor online' },
  { id: 'page-upload', label: 'Unggah video', hint: 'Video utuh atau potong bagian dari file lokal', to: '/upload', kind: 'page', keywords: 'upload unggah file lokal drag drop import potong trim bagian' },
  { id: 'page-library', label: 'Pustaka', hint: 'Semua video yang tersimpan', to: '/library', kind: 'page', keywords: 'pustaka library video daftar koleksi' },
  { id: 'page-subtitles', label: 'Subtitle & transkrip', hint: 'Transkripsi ucapan menjadi teks', to: '/subtitles', kind: 'page', keywords: 'subtitle transkrip transkripsi transcribe srt vtt teks' },
  { id: 'page-translate', label: 'Terjemahan per video', hint: 'Buka video di Pustaka untuk menerjemahkan', to: '/library', kind: 'page', keywords: 'terjemahan translate bahasa subtitle' },
  { id: 'page-queue', label: 'Antrean', hint: 'Pekerjaan langsung dan riwayat job', to: '/queue', kind: 'page', keywords: 'antrean queue job riwayat proses pekerjaan' },
  { id: 'page-providers', label: 'Provider', hint: 'Rantai terjemahan', to: '/providers', kind: 'page', keywords: 'provider model kesehatan cadangan fallback' },
  { id: 'page-settings', label: 'Pengaturan', hint: 'Bahasa, subtitle, dan jalur pemrosesan', to: '/settings', kind: 'page', keywords: 'pengaturan settings bahasa subtitle global' },
];

const normalize = (s: string) => s.trim().toLowerCase();

/**
 * Hasil pencarian frontend atas halaman nyata lalu judul media dari API.
 * Query kosong tidak menghasilkan apa-apa; urutan media mengikuti daftar API.
 */
export function searchItems(query: string, media: MediaRecord[], limit = 8): SearchResult[] {
  const q = normalize(query);
  if (!q) return [];
  const pages: SearchResult[] = SEARCH_PAGES.filter((p) => normalize(`${p.label} ${p.hint} ${p.keywords}`).includes(q)).map(
    ({ keywords: _keywords, ...rest }) => rest,
  );
  const videos: SearchResult[] = media
    .filter((m) => normalize(m.display_name).includes(q))
    .map((m) => ({ id: `video-${m.id}`, label: m.display_name, hint: 'Video di Pustaka', to: `/watch/${m.id}`, kind: 'video' as const }));
  return [...pages, ...videos].slice(0, limit);
}

/* ---------- dashboard padat rev3: KPI, grafik, aktivitas langsung ---------- */

import type { DashboardStats } from '../types';

export interface DashboardKpis {
  totalVideos: number;
  originalBytes: number;
  totalDurationSecs: number;
  succeeded: number | null;
  failed: number | null;
  active: number | null;
  transcripts: number;
  translations: number;
  avgCompletionSecs: number | null;
}

/** KPI dari daftar media nyata + agregat backend; stats belum termuat = null, bukan 0. */
export function dashboardKpis(media: MediaRecord[], stats: DashboardStats | null): DashboardKpis {
  return {
    totalVideos: media.length,
    originalBytes: media.reduce((sum, m) => sum + m.size_bytes, 0),
    totalDurationSecs: media.reduce((sum, m) => sum + (m.info.duration_secs ?? 0), 0),
    succeeded: stats ? stats.totals.succeeded : null,
    failed: stats ? stats.totals.failed : null,
    active: stats ? stats.totals.queued + stats.totals.running : null,
    transcripts: media.filter((m) => m.transcript).length,
    translations: media.reduce((sum, m) => sum + m.translations.length, 0),
    avgCompletionSecs: stats ? stats.totals.avg_completion_secs : null,
  };
}

export interface DayPoint {
  day: string;
  label: string;
  transcribe: number;
  translate: number;
  imports: number;
  prepare: number;
  trim: number;
  failed: number;
  total: number;
}

const dayKey = (d: Date) =>
  `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;

/**
 * Deret harian lengkap `days` hari berakhir hari ini (tanggal lokal browser),
 * hari tanpa job bernilai 0 apa adanya. Baris backend di luar jendela diabaikan.
 */
export function dailySeries(stats: DashboardStats | null, now: Date, days = 30): DayPoint[] {
  const byDay = new Map((stats?.daily ?? []).map((d) => [d.day, d]));
  const out: DayPoint[] = [];
  for (let i = days - 1; i >= 0; i--) {
    const date = new Date(now.getFullYear(), now.getMonth(), now.getDate() - i);
    const key = dayKey(date);
    const row = byDay.get(key);
    out.push({
      day: key,
      label: date.toLocaleDateString('id-ID', { day: 'numeric', month: 'short' }),
      transcribe: row?.transcribe ?? 0,
      translate: row?.translate ?? 0,
      imports: (row?.import_url ?? 0) + (row?.import_cloud ?? 0),
      prepare: row?.prepare_playback ?? 0,
      trim: row?.trim_video ?? 0,
      failed: row?.failed ?? 0,
      total: row?.total ?? 0,
    });
  }
  return out;
}

/** Titik polyline SVG; nilai semua nol menjadi garis dasar datar, bukan garis contoh. */
export function chartPoints(values: number[], width: number, height: number, max: number): string {
  if (values.length === 0) return '';
  const top = Math.max(1, max);
  const stepX = values.length > 1 ? width / (values.length - 1) : 0;
  return values
    .map((v, i) => `${(i * stepX).toFixed(1)},${(height - (Math.min(v, top) / top) * (height - 6) - 3).toFixed(1)}`)
    .join(' ');
}

export function formatAvgCompletion(secs: number | null): string {
  if (secs == null || !Number.isFinite(secs) || secs < 0) return '—';
  if (secs < 60) return `${Math.round(secs)} dtk`;
  if (secs < 3600) return `${(secs / 60).toFixed(secs < 600 ? 1 : 0).replace('.', ',')} mnt`;
  return `${(secs / 3600).toFixed(1).replace('.', ',')} jam`;
}

/** Waktu relatif jujur dari timestamp backend; masa depan kecil dianggap baru saja. */
export function relativeTime(unixSecs: number, nowSecs: number): string {
  const diff = Math.max(0, nowSecs - unixSecs);
  if (diff < 60) return 'baru saja';
  if (diff < 3600) return `${Math.floor(diff / 60)} mnt lalu`;
  if (diff < 86400) return `${Math.floor(diff / 3600)} jam lalu`;
  if (diff < 30 * 86400) return `${Math.floor(diff / 86400)} hari lalu`;
  return new Date(unixSecs * 1000).toLocaleDateString('id-ID', { dateStyle: 'medium' });
}

/** Job terbaru untuk Aktivitas Langsung: aktif dulu, lalu terakhir berubah. */
export function liveActivity(jobs: Job[], limit = 6): Job[] {
  return jobs
    .slice()
    .sort((a, b) => {
      const rank = (j: Job) => (j.status === 'running' ? 0 : j.status === 'queued' ? 1 : 2);
      return rank(a) - rank(b) || b.updated_at - a.updated_at || b.created_at - a.created_at;
    })
    .slice(0, limit);
}
