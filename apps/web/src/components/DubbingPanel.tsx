import { useState } from 'react';
import type { AudioChoice, AudioPlan } from '../lib/dubbing';
import { dubAvailability, dubbingCounts, dubbingInfoFor, dubbingProvenance, dubbingSummary } from '../lib/dubbing';
import { chainRefs, effectiveRefs, hasRemote, isMockChain, mixedProvenanceNote, sameMockness, selectableVoices } from '../lib/providers';
import { progressLabel } from '../lib/jobs';
import { languageLabel, setOverride } from '../lib/options';
import { formatTimecode } from '../lib/transcript';
import type { DubbedSegmentStatus, Dubbing, Job, MediaRecord, TtsStatus, VideoOverrides, VideoSettingsResponse } from '../types';

interface Props {
  rec: MediaRecord;
  settings: VideoSettingsResponse | null;
  tts: TtsStatus | null;
  /** Job dub bahasa tujuan yang sedang ditampilkan saja (bahasa lain disaring di pemanggil). */
  job: Job | undefined;
  /** Manifest yang sudah dikonfirmasi GET /dubbing; null bila belum ada, basi, atau belum selesai diperiksa. */
  dubbing: Dubbing | null;
  /** Pemeriksaan GET /dubbing untuk bahasa ini sudah selesai (agar hasil lama tidak dituduh basi terlalu cepat). */
  dubbingChecked: boolean;
  /** Pilihan audio yang sudah divalidasi perencana (lib/dubbing). */
  audio: AudioPlan;
  saving?: boolean;
  error?: string | null;
  onSave: (next: VideoOverrides) => void;
  onAudioChoice: (choice: AudioChoice) => void;
  onCreate: (voice: string | null) => void;
  onCancel: (jobId: string) => void;
  onRetry: (jobId: string) => void;
  onDelete: (lang: string) => void;
}

const FOLLOW = '__follow__';

const SEGMENT_LABEL: Record<Exclude<DubbedSegmentStatus, 'ok'>, string> = {
  pending: 'belum selesai',
  failed: 'gagal',
  unsyncable: 'tidak muat di slotnya',
  skipped: 'tanpa terjemahan',
};

/** Dubbing per video: saklar, pilihan audio asli/dubbing, status dan aksi job. Presentasional. */
export function DubbingPanel({ rec, settings, tts, job, dubbing: givenDubbing, dubbingChecked, audio, saving, error, onSave, onAudioChoice, onCreate, onCancel, onRetry, onDelete }: Props) {
  const [confirming, setConfirming] = useState(false);
  const [pickedVoice, setPickedVoice] = useState('');
  if (!settings)
    return (
      <section className="dub-panel" aria-label="Dubbing">
        <p className="muted">Memuat pengaturan video…</p>
        {error && (
          <p className="alert" role="alert">
            {error}
          </p>
        )}
      </section>
    );

  const { global, overrides, effective: eff } = settings;
  // Bahasa/video bisa baru saja berganti sebelum manifest lama dibersihkan pemanggil.
  const dubbing = givenDubbing && givenDubbing.video_id === rec.id && givenDubbing.target_language === eff.target_language ? givenDubbing : null;
  // Gabungan suara rantai, hanya bila semuanya membatasi suaranya (lihat lib/providers).
  const voices = selectableVoices(tts?.providers ?? []);
  // Pilihan suara yang tidak lagi dikenal provider (provider diganti) jatuh ke bawaan, bukan dikirim apa adanya.
  const voiceSel = voices.includes(pickedVoice) ? pickedVoice : '';
  const requestedVoice = voiceSel || tts?.default_voice || null;
  const avail = dubAvailability({ rec, eff, tts, job, dubbing, voice: requestedVoice });
  const info = dubbingInfoFor(rec, eff.target_language);
  const stale = dubbingChecked && !dubbing && info !== null;
  const active = job?.status === 'queued' || job?.status === 'running';
  const pct = Math.round((job?.progress ?? 0) * 100);
  const failed = job && (job.status === 'failed' || job.status === 'cancelled');
  const counts = dubbing ? dubbingCounts(dubbing) : null;
  const issues = dubbing?.segments.filter((s) => s.status !== 'ok') ?? [];
  const dubbed = audio.choice === 'dubbed';
  const dubSel = overrides.dubbing_enabled == null ? FOLLOW : overrides.dubbing_enabled ? 'on' : 'off';
  const mixed = dubbing ? mixedProvenanceNote(dubbingProvenance(dubbing)) : null;
  // Melanjutkan hasil lama hanya bila suara sama dan mock/nyata tidak berganti;
  // rantai nyata yang berubah tetap melanjutkan manifest yang sama di backend.
  const resumable =
    !!dubbing && !!tts && dubbing.voice === requestedVoice && sameMockness(effectiveRefs(dubbing.providers, dubbing.provider, dubbing.provider_kind), chainRefs(tts.providers));

  return (
    <section className="dub-panel" aria-label="Dubbing">
      <div className="tp-head">
        <span>
          <strong>Dubbing AI</strong> · {eff.dubbing_enabled ? `ke ${languageLabel(eff.target_language)}` : 'dimatikan untuk video ini'}
        </span>
        {dubbed && (
          <button className="btn" onClick={() => onAudioChoice('original')}>
            Kembali ke audio asli
          </button>
        )}
      </div>

      <div className="tr-grid">
        <label htmlFor="dub-enabled">Dubbing</label>
        <select
          id="dub-enabled"
          value={dubSel}
          disabled={saving}
          onChange={(e) => onSave(setOverride(overrides, 'dubbing_enabled', e.target.value === FOLLOW ? null : e.target.value === 'on'))}
        >
          <option value={FOLLOW}>{`Ikuti global (${global.dubbing_enabled ? 'aktif' : 'mati'})`}</option>
          <option value="on">Aktif untuk video ini</option>
          <option value="off">Mati untuk video ini</option>
        </select>

        {voices.length > 0 && (
          <>
            <label htmlFor="dub-voice">Suara</label>
            <select id="dub-voice" value={voiceSel} disabled={active} onChange={(e) => setPickedVoice(e.target.value)}>
              <option value="">{`Bawaan${tts?.default_voice ? ` (${tts.default_voice})` : ''}`}</option>
              {voices.map((v) => (
                <option key={v} value={v}>
                  {v}
                </option>
              ))}
            </select>
          </>
        )}

        <span id="dub-audio-label">Audio</span>
        <span className="tp-actions" role="group" aria-labelledby="dub-audio-label">
          <button className={`btn${dubbed ? '' : ' btn-primary'}`} data-audio="original" aria-pressed={!dubbed} onClick={() => onAudioChoice('original')}>
            Asli
          </button>
          <button className={`btn${dubbed ? ' btn-primary' : ''}`} data-audio="dubbed" aria-pressed={dubbed} disabled={!audio.canDub} onClick={() => onAudioChoice('dubbed')}>
            Dubbing
          </button>
        </span>
      </div>
      {dubbed && <p className="muted">Memutar trek dubbing; audio asli dibisukan, subtitle tetap mengikuti pengaturan Anda.</p>}
      {audio.note && <p className="muted">{audio.note}</p>}
      {!eff.translation_enabled && <p className="muted">Dubbing memakai hasil terjemahan, jadi ikut berhenti selama terjemahan mati.</p>}

      {((tts && isMockChain(tts.providers)) || dubbing?.provider_kind === 'mock') && (
        <p className="alert" role="status">
          Provider TTS <strong>tiruan</strong> (untuk uji coba): audio dubbing yang dihasilkan adalah <strong>nada tiruan, bukan suara</strong>.
        </p>
      )}
      {tts && hasRemote(tts.providers) && <p className="muted">Ada provider TTS di host lain dalam rantai: teks terjemahan dikirim lewat jaringan bila provider itu yang dipakai.</p>}

      {active && job && (
        <div className="prepare" aria-live="polite">
          <span>{progressLabel(job)}</span>
          {job.status === 'running' && (
            <div className="bar" role="progressbar" aria-label="Progres dubbing" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
              <i style={{ width: `${pct}%` }} />
            </div>
          )}
          <button className="btn" onClick={() => onCancel(job.id)}>
            Batalkan
          </button>
        </div>
      )}

      {!active && failed && job && (
        <div className="alert" role="alert">
          {job.status === 'failed' ? job.error ?? 'Dubbing gagal.' : 'Dubbing dibatalkan.'}{' '}
          <button className="btn" onClick={() => onRetry(job.id)}>
            Coba lagi
          </button>
        </div>
      )}

      {!active && (
        <div className="tr-actions">
          <button className="btn btn-primary" disabled={!avail.canStart} onClick={() => onCreate(voiceSel || null)}>
            {counts && (counts.failed > 0 || counts.pending > 0) && resumable ? 'Lanjutkan dubbing yang belum selesai' : 'Buat dubbing'}
          </button>
          {avail.reason && <span className="muted">{avail.reason}</span>}
          {avail.canStart && avail.note && <span className="muted">{avail.note}</span>}
        </div>
      )}

      {stale && (
        <p className="muted" role="status">
          Dubbing lama ke {languageLabel(eff.target_language)} sudah tidak berlaku (terjemahan berubah atau hasilnya hilang), jadi treknya tidak ditawarkan. Buat lagi untuk menggantinya.
        </p>
      )}

      {dubbing && counts && (
        <div className="dub-result" role="status">
          <p>
            {job?.status === 'succeeded' && !failed ? 'Selesai. ' : ''}
            {dubbingSummary(dubbing)}.{mixed ? ` ${mixed}` : ''}
          </p>
          {counts.unsyncable > 0 && (
            <p className="muted">
              {counts.unsyncable} segmen audionya tidak muat di ruang waktunya walau dipercepat sampai 1,25×, jadi hening di trek dubbing dan teksnya tampil lewat subtitle
              {eff.subtitle_mode === 'off' ? ' — subtitle sedang dimatikan, nyalakan untuk melihatnya' : ''}. Audio tidak dipotong dan tidak menabrak segmen berikutnya.
            </p>
          )}
          {(counts.failed > 0 || counts.pending > 0) && (
            <p className="muted">
              Hasilnya masih parsial{dubbing.track_file ? ': trek yang ada hanya berisi segmen yang berhasil, sisanya hening' : ' dan belum ada trek yang bisa diputar'}. Coba lagi hanya mengulang segmen yang gagal atau belum selesai.
            </p>
          )}
          {counts.skipped > 0 && <p className="muted">{counts.skipped} segmen dilewati karena tidak ada terjemahan yang valid.</p>}
          {issues.length > 0 && (
            <details className="dub-issues">
              <summary>{issues.length} segmen tidak masuk trek</summary>
              <ul>
                {issues.map((s) => (
                  <li key={s.id}>
                    {formatTimecode(s.start)} · {SEGMENT_LABEL[s.status as Exclude<DubbedSegmentStatus, 'ok'>]}
                    {s.error ? `: ${s.error}` : ''}
                  </li>
                ))}
              </ul>
            </details>
          )}
        </div>
      )}

      {(dubbing || stale) && (
        <div className="tr-actions">
          {confirming ? (
            <>
              <button
                className="btn btn-danger"
                onClick={() => {
                  setConfirming(false);
                  onDelete(eff.target_language);
                }}
              >
                Ya, hapus dubbing
              </button>
              <button className="btn" onClick={() => setConfirming(false)}>
                Batal
              </button>
            </>
          ) : (
            <button className="btn" onClick={() => setConfirming(true)}>
              Hapus dubbing
            </button>
          )}
        </div>
      )}
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
