import { describe, expect, it } from 'vitest';
import { activeJob, focusJob, jobPercent, jobSubject, mediaStatusLabel, mediaSummary, orbState, recentActivity, searchItems, TERMINAL_WINDOW_SECS } from './dashboard';
import type { Job, JobKind, MediaRecord } from '../types';

const job = (o: Partial<Job>): Job => ({
  id: 'j1', kind: 'transcribe', media_id: 'm1', status: 'queued', progress: 0, error: null, params: null, attempts: 0, created_at: 1, updated_at: 1, ...o,
});

const media = (o: Partial<MediaRecord> = {}): MediaRecord => ({
  id: 'm1',
  display_name: 'Video Pembelajaran',
  size_bytes: 1024,
  created_at: 10,
  file_name: 'm1.mp4',
  info: { container: 'mp4', duration_secs: 90, bit_rate: null, video: { codec: 'h264', width: 1280, height: 720, fps: 30 }, audio: [] },
  browser_playable: true,
  playback_note: null,
  playback_file: null,
  source_url: null,
  transcript: null,
  overrides: null,
  translations: [],
  dubbings: [],
  ...o,
});

describe('job fokus dan orb', () => {
  it('siap tanpa job, dan SSE putus dinyatakan sebagai menyambung ulang', () => {
    expect(orbState([], true, 100)).toEqual({ phase: 'idle', job: null, live: true, percent: null, label: 'Siap' });
    expect(orbState([], false, 100).label).toBe('Menyambung ulang…');
  });

  it('berjalan tertua mengalahkan antre dan berjalan yang lebih baru', () => {
    const jobs = [
      job({ id: 'antre', status: 'queued', created_at: 1 }),
      job({ id: 'baru', status: 'running', created_at: 9 }),
      job({ id: 'lama', status: 'running', created_at: 3 }),
    ];
    expect(activeJob(jobs)?.id).toBe('lama');
    expect(focusJob(jobs, 100)?.id).toBe('lama');
  });

  it('antre tertua tanpa persen palsu', () => {
    const state = orbState([job({ id: 'b', created_at: 5 }), job({ id: 'a', kind: 'translate', created_at: 2, progress: 0.4 })], true, 100);
    expect(state.job?.id).toBe('a');
    expect(state.phase).toBe('queued');
    expect(state.percent).toBeNull();
    expect(state.label).toBe('Terjemahan · Menunggu antrean');
  });

  it('semua jenis berjalan memakai kata kerja dan persen backend apa adanya', () => {
    const cases: [JobKind, string][] = [
      ['import_url', 'Mengunduh 37%'],
      ['prepare_playback', 'Mengonversi 37%'],
      ['transcribe', 'Mentranskripsi 37%'],
      ['translate', 'Menerjemahkan 37%'],
      ['dub', 'Mendubbing 37%'],
    ];
    for (const [kind, label] of cases) {
      const state = orbState([job({ kind, status: 'running', progress: 0.374 })], true, 100);
      expect(state.label).toBe(label);
      expect(state.percent).toBe(37);
      expect(state.job?.kind).toBe(kind);
    }
    // Progres backend dapat sesaat tetap nol; orb tidak mengarang kemajuan.
    expect(orbState([job({ status: 'running', progress: 0 })], true, 100).percent).toBe(0);
    expect(jobPercent(job({ progress: 1.4 }))).toBe(100);
    expect(jobPercent(job({ progress: -0.2 }))).toBe(0);
  });

  it('terminal terakhir hanya sesaat, termasuk tepat di batas jendela', () => {
    const done = job({ status: 'succeeded', updated_at: 100, progress: 1 });
    expect(orbState([done], true, 100 + TERMINAL_WINDOW_SECS)).toMatchObject({ phase: 'succeeded', percent: null, label: 'Transkripsi · Selesai' });
    expect(orbState([done], true, 101 + TERMINAL_WINDOW_SECS).phase).toBe('idle');
    expect(orbState([job({ kind: 'dub', status: 'failed', updated_at: 100 })], true, 110).label).toBe('Dubbing · Gagal');
    expect(orbState([job({ kind: 'import_url', status: 'cancelled', updated_at: 100 })], true, 110).label).toBe('Impor dari tautan · Dibatalkan');
    // Yang terakhir berubah menang, bukan yang terakhir dibuat.
    const jobs = [job({ id: 'dibuat-baru', status: 'failed', created_at: 90, updated_at: 95 }), job({ id: 'selesai-baru', status: 'succeeded', created_at: 1, updated_at: 99 })];
    expect(focusJob(jobs, 100)?.id).toBe('selesai-baru');
  });

  it('job aktif mengalahkan terminal yang baru selesai', () => {
    const jobs = [job({ id: 'selesai', status: 'succeeded', updated_at: 99 }), job({ id: 'antre', status: 'queued', created_at: 50 })];
    expect(focusJob(jobs, 100)?.id).toBe('antre');
  });

  it('SSE putus meredupkan tanpa menghapus data job terakhir', () => {
    const state = orbState([job({ status: 'running', progress: 0.5 })], false, 100);
    expect(state).toMatchObject({ phase: 'running', live: false, percent: 50, label: 'Menyambung ulang…' });
    expect(state.job?.id).toBe('j1');
  });
});

describe('aktivitas dan ringkasan media', () => {
  it('subjek job: nama media, host impor saja, atau media dihapus', () => {
    expect(jobSubject(job({}), [media()])).toBe('Video Pembelajaran');
    const impor = job({ kind: 'import_url', media_id: null, params: { url: 'https://contoh.com/watch?v=rahasia' } });
    expect(jobSubject(impor, [])).toBe('contoh.com');
    expect(jobSubject(job({ media_id: 'hilang' }), [media()])).toBe('Media dihapus');
    expect(jobSubject(job({}), null)).toBe('Memuat media…');
  });

  it('media terbaru dulu dengan job aktif sebagai wakil, tanpa mengubah input', () => {
    const items = [media({ id: 'lama', created_at: 1 }), media({ id: 'baru', created_at: 9 })];
    const jobs = [
      job({ id: 'selesai', media_id: 'baru', status: 'succeeded', created_at: 20, updated_at: 30 }),
      job({ id: 'jalan', media_id: 'baru', status: 'running', created_at: 10, updated_at: 11 }),
    ];
    const activity = recentActivity(items, jobs);
    expect(activity.map((a) => a.media.id)).toEqual(['baru', 'lama']);
    expect(activity[0].job?.id).toBe('jalan');
    expect(activity[1].job).toBeUndefined();
    expect(items[0].id).toBe('lama');
    expect(recentActivity(items, [], 1)).toHaveLength(1);
  });

  it('label status dari job dan ringkasan nyata, tanpa klaim suara', () => {
    expect(mediaStatusLabel(media(), job({ status: 'running', progress: 0.5 }))).toBe('Transkripsi · Mentranskripsi 50%');
    expect(mediaStatusLabel(media(), undefined)).toBe('Siap diputar');
    expect(mediaStatusLabel(media({ browser_playable: false }), undefined)).toBe('Perlu penyiapan pemutaran');
    expect(mediaStatusLabel(media({ browser_playable: false, playback_file: 'm1.mp4' }), undefined)).toBe('Siap diputar');
    expect(mediaStatusLabel(media(), job({ kind: 'translate', status: 'failed' }))).toBe('Terjemahan · Gagal');
    const lengkap = media({
      transcript: { language: 'en', segment_count: 4, duration: 90, model: 'uji', created_at: 1 },
      translations: [{ source_language: 'en', target_language: 'id', provider: 'uji', providers: [], segment_count: 4, translated_count: 4, failed_count: 0, updated_at: 2 }],
      dubbings: [
        {
          target_language: 'id', provider: 'uji', providers: [], provider_kind: 'mock', voice: null, segment_count: 4, dubbed_count: 4,
          failed_count: 0, unsyncable_count: 0, skipped_count: 0, pending_count: 0, has_track: true, track_duration_secs: 90, updated_at: 3,
        },
      ],
    });
    expect(mediaStatusLabel(lengkap, job({ status: 'succeeded' }))).toBe('Transkrip en · Terjemahan id · Dubbing id');
  });

  it('ringkasan hanya jumlah video dan ukuran file asli', () => {
    expect(mediaSummary([])).toEqual({ count: 0, originalBytes: 0 });
    expect(mediaSummary([media({ size_bytes: 100 }), media({ id: 'm2', size_bytes: 250 })])).toEqual({ count: 2, originalBytes: 350 });
  });
});

describe('pencarian header', () => {
  const items = [media(), media({ id: 'm2', display_name: 'Kuliah Bahasa' })];

  it('query kosong tidak menghasilkan apa-apa', () => {
    expect(searchItems('', items)).toEqual([]);
    expect(searchItems('   ', items)).toEqual([]);
  });

  it('menemukan rute nyata dan memetakan terjemahan/dubbing ke Pustaka', () => {
    expect(searchItems('antrean', items).map((r) => r.to)).toContain('/queue');
    const dub = searchItems('dubbing', items).find((r) => r.label === 'Dubbing per video');
    expect(dub?.to).toBe('/library');
    expect(dub?.hint).toContain('Pustaka');
    expect(searchItems('transcribe', items).map((r) => r.to)).toContain('/subtitles');
  });

  it('menemukan judul media tanpa peka huruf besar dan menautkan ke video', () => {
    const found = searchItems('PEMBELAJARAN', items);
    expect(found).toEqual([{ id: 'video-m1', label: 'Video Pembelajaran', hint: 'Video di Pustaka', to: '/watch/m1', kind: 'video' }]);
  });

  it('tidak ada hasil dan batas jumlah dihormati', () => {
    expect(searchItems('tidak-ada-yang-cocok', items)).toEqual([]);
    expect(searchItems('video', items, 2)).toHaveLength(2);
  });
});
