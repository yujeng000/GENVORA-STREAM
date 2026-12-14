import { describe, expect, it } from 'vitest';
import { activeCount, hostOf, importUrlOf, jobPageQuery, KIND_LABEL, latestJobFor, mergeJobList, needsRefresh, needsTranscriptRefresh, pageInfo, progressLabel, sortJobsForQueue, upsertJob } from './jobs';
import type { Job, MediaRecord } from '../types';

const job = (o: Partial<Job>): Job => ({
  id: 'j1', kind: 'prepare_playback', media_id: 'm1', status: 'queued', progress: 0, error: null, params: null, attempts: 0, created_at: 1, updated_at: 1, ...o,
});

describe('jobs', () => {
  it('upsert mengganti job yang sama dan menambah yang baru (terbaru di atas)', () => {
    const a = job({ id: 'a', created_at: 1 });
    const list = upsertJob([a], job({ id: 'b', created_at: 2 }));
    expect(list.map((j) => j.id)).toEqual(['b', 'a']);
    const updated = upsertJob(list, job({ id: 'a', created_at: 1, status: 'running', progress: 0.4 }));
    expect(updated).toHaveLength(2);
    expect(updated.find((j) => j.id === 'a')?.status).toBe('running');
    expect(list.find((j) => j.id === 'a')?.status).toBe('queued'); // input tidak diubah
  });

  it('upsert mengabaikan snapshot basi yang tiba sesudah SSE (cancel vs terminal)', () => {
    const cancelled = [job({ id: 'a', status: 'cancelled', attempts: 1 })];
    // Respons cancel yang masih "running" pada attempt yang sama tidak boleh menimpa.
    expect(upsertJob(cancelled, job({ id: 'a', status: 'running', attempts: 1, progress: 0.1 }))[0].status).toBe('cancelled');
    // Retry sah: terminal -> queued (attempts sama), lalu running dengan attempts naik.
    const queued = upsertJob(cancelled, job({ id: 'a', status: 'queued', attempts: 1 }));
    expect(queued[0].status).toBe('queued');
    expect(upsertJob(queued, job({ id: 'a', status: 'running', attempts: 2 }))[0].status).toBe('running');
    // Respons pembuatan job (queued, attempts 0) sesudah SSE running juga basi.
    const running = [job({ id: 'a', status: 'running', attempts: 1, progress: 0.5 })];
    expect(upsertJob(running, job({ id: 'a', status: 'queued', attempts: 0 }))[0].status).toBe('running');
  });

  it('mergeJobList tidak menimpa event SSE yang tiba selama daftar dimuat', () => {
    const fetched = [job({ id: 'a', status: 'running', attempts: 1 }), job({ id: 'b', created_at: 2, status: 'succeeded' })];
    const current = [job({ id: 'a', status: 'failed', attempts: 1, error: 'mesin mati' }), job({ id: 'c', created_at: 3, status: 'queued' }), job({ id: 'b', created_at: 2, status: 'running' })];
    const merged = mergeJobList(fetched, current, new Set(['a', 'c']));
    expect(merged.find((j) => j.id === 'a')?.status).toBe('failed'); // SSE terminal menang atas snapshot basi
    expect(merged.find((j) => j.id === 'c')?.status).toBe('queued'); // job baru selama muat tidak hilang
    expect(merged.find((j) => j.id === 'b')?.status).toBe('succeeded'); // yang tidak tersentuh mengikuti server
  });

  it('latestJobFor memilih job terbaru untuk media', () => {
    const jobs = [job({ id: 'old', created_at: 1, status: 'failed' }), job({ id: 'new', created_at: 5 }), job({ id: 'x', media_id: 'm2', created_at: 9 })];
    expect(latestJobFor(jobs, 'm1')?.id).toBe('new');
    expect(latestJobFor(jobs, 'zzz')).toBeUndefined();
  });

  it('latestJobFor dapat disaring menurut jenis', () => {
    const jobs = [job({ id: 'p', created_at: 1 }), job({ id: 't', kind: 'transcribe', created_at: 5 })];
    expect(latestJobFor(jobs, 'm1')?.id).toBe('t');
    expect(latestJobFor(jobs, 'm1', 'prepare_playback')?.id).toBe('p');
    expect(latestJobFor(jobs, 'm1', 'transcribe')?.id).toBe('t');
  });

  it('label menurut jenis job', () => {
    expect(KIND_LABEL.transcribe).toBe('Transkripsi');
    expect(progressLabel(job({ kind: 'transcribe', status: 'running', progress: 0.5 }))).toBe('Mentranskripsi 50%');
  });

  it('job impor: label, host, dan URL', () => {
    const j = job({ kind: 'import_url', media_id: null, status: 'running', progress: 0.37, params: { url: 'https://contoh.com/watch?v=1' } });
    expect(KIND_LABEL.import_url).toBe('Impor dari tautan');
    expect(progressLabel(j)).toBe('Mengunduh 37%');
    expect(importUrlOf(j)).toBe('https://contoh.com/watch?v=1');
    expect(hostOf(importUrlOf(j))).toBe('contoh.com');
    expect(hostOf('bukan url')).toBe('');
    expect(hostOf(null)).toBe('');
    expect(importUrlOf(job({}))).toBe('');
  });

  it('label job dubbing untuk panel dan Antrean', () => {
    expect(KIND_LABEL.dub).toBe('Dubbing');
    expect(progressLabel(job({ kind: 'dub', status: 'running', progress: 0.426 }))).toBe('Mendubbing 43%');
    expect(progressLabel(job({ kind: 'dub', status: 'queued' }))).toBe('Menunggu antrean');
  });

  it('latestJobFor dengan target: job dub bahasa lain tidak menimpa panel, tanpa target perilaku lama', () => {
    const jobs = [
      job({ id: 'dub-id', kind: 'dub', created_at: 1, status: 'failed', params: { target: 'id', voice: null } }),
      job({ id: 'dub-en', kind: 'dub', created_at: 9, status: 'running', params: { target: 'en', voice: null } }),
      job({ id: 'tr-en', kind: 'translate', created_at: 8, params: { source: 'en', target: 'en' } }),
      job({ id: 'dub-rusak', kind: 'dub', created_at: 10, params: { target: 3 } }),
    ];
    expect(latestJobFor(jobs, 'm1', 'dub', 'id')?.id).toBe('dub-id');
    expect(latestJobFor(jobs, 'm1', 'dub', 'en')?.id).toBe('dub-en');
    expect(latestJobFor(jobs, 'm1', 'dub', 'ja')).toBeUndefined();
    expect(latestJobFor(jobs, 'm1', 'translate')?.id).toBe('tr-en'); // terjemahan tidak ikut disaring
    expect(latestJobFor(jobs, 'm1', 'dub')?.id).toBe('dub-rusak');
  });

  it('needsTranscriptRefresh hanya bila job sukses dan rekaman belum punya transkrip', () => {
    const rec = { transcript: null } as MediaRecord;
    expect(needsTranscriptRefresh(rec, job({ kind: 'transcribe', status: 'succeeded' }))).toBe(true);
    expect(needsTranscriptRefresh({ transcript: { language: 'en' } } as MediaRecord, job({ status: 'succeeded' }))).toBe(false);
    expect(needsTranscriptRefresh(rec, job({ status: 'running' }))).toBe(false);
  });

  it('activeCount hanya menghitung queued dan running', () => {
    expect(activeCount([job({ status: 'queued' }), job({ id: '2', status: 'running' }), job({ id: '3', status: 'failed' }), job({ id: '4', status: 'succeeded' })])).toBe(2);
  });

  it('label progres', () => {
    expect(progressLabel(job({ status: 'running', progress: 0.426 }))).toBe('Mengonversi 43%');
    expect(progressLabel(job({ status: 'cancelled' }))).toBe('Dibatalkan');
  });

  it('needsRefresh hanya bila job sukses tetapi rekaman belum punya playback_file', () => {
    const rec = { browser_playable: false, playback_file: null } as MediaRecord;
    expect(needsRefresh(rec, job({ status: 'succeeded' }))).toBe(true);
    expect(needsRefresh({ ...rec, playback_file: 'playback.mp4' }, job({ status: 'succeeded' }))).toBe(false);
    expect(needsRefresh(rec, job({ status: 'running' }))).toBe(false);
    expect(needsRefresh(null, job({ status: 'succeeded' }))).toBe(false);
  });
});

describe('riwayat antrean berhalaman (v0.6)', () => {
  it('urutan yang sama dengan backend: berjalan, antre terlama, selesai terbaru', () => {
    const jobs = [
      job({ id: 'selesai-lama', status: 'succeeded', created_at: 1 }),
      job({ id: 'antre-baru', status: 'queued', created_at: 9 }),
      job({ id: 'gagal-baru', status: 'failed', created_at: 8 }),
      job({ id: 'antre-lama', status: 'queued', created_at: 2 }),
      job({ id: 'jalan', status: 'running', created_at: 5 }),
    ];
    expect(sortJobsForQueue(jobs).map((j) => j.id)).toEqual(['jalan', 'antre-lama', 'antre-baru', 'gagal-baru', 'selesai-lama']);
    expect(jobs[0]?.id).toBe('selesai-lama'); // input tidak diubah
  });

  it('query halaman hanya mengirim saringan yang diisi', () => {
    expect(jobPageQuery({ status: '', kind: '' }, 0)).toBe('limit=25&offset=0');
    expect(jobPageQuery({ status: 'failed', kind: 'dub' }, 2)).toBe('limit=25&offset=50&status=failed&kind=dub');
    expect(jobPageQuery({ status: '', kind: '' }, -1)).toContain('offset=0');
  });

  it('hitungan halaman dari total backend, termasuk kosong dan halaman terakhir', () => {
    expect(pageInfo(60, 25, 25, 25)).toEqual({ page: 2, pages: 3, hasPrev: true, hasNext: true, from: 26, to: 50 });
    expect(pageInfo(60, 25, 50, 10)).toEqual({ page: 3, pages: 3, hasPrev: true, hasNext: false, from: 51, to: 60 });
    expect(pageInfo(0, 25, 0, 0)).toEqual({ page: 1, pages: 1, hasPrev: false, hasNext: false, from: 0, to: 0 });
    expect(pageInfo(25, 25, 0, 25).hasNext).toBe(false);
  });
});
