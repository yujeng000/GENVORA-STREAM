import { useState } from 'react';
import { applyOverrides, hasOverrides, LANGUAGES, languageLabel, SOURCE_LANGUAGES, SUBTITLE_MODES, setOverride, sourceLabel } from '../lib/options';
import { progressLabel } from '../lib/jobs';
import { translateAvailability, translationFor, translationProvenance, translationSummary } from '../lib/translation';
import { effectiveRefs, hasRemote, isMockChain, isMockRef, mixedProvenanceNote } from '../lib/providers';
import { api } from '../services/api';
import type { Job, MediaRecord, SubtitleMode, Translation, TranslationStatus, VideoOverrides, VideoSettingsResponse } from '../types';

interface Props {
  rec: MediaRecord;
  settings: VideoSettingsResponse | null;
  provider: TranslationStatus | null;
  job: Job | undefined;
  /** Manifest terjemahan terkonfirmasi bila sudah dimuat pemanggil, untuk provenans segmen yang sebenarnya. */
  translation?: Translation | null;
  saving?: boolean;
  /** Galat pengaturan atau aksi (ditampilkan apa adanya). */
  error?: string | null;
  onSave: (next: VideoOverrides) => void;
  onTranslate: () => void;
  onCancel: (jobId: string) => void;
  onRetry: (jobId: string) => void;
  onDelete: (lang: string) => void;
}

const FOLLOW = '__follow__';

/** Pengaturan terjemahan per video + status/aksi job. Presentasional: seluruh state datang dari props. */
export function TranslationPanel({ rec, settings, provider, job, translation: givenTranslation, saving, error, onSave, onTranslate, onCancel, onRetry, onDelete }: Props) {
  const [confirming, setConfirming] = useState(false);
  if (!settings) return <section className="tr-panel" aria-label="Terjemahan"><p className="muted">Memuat pengaturan video…</p>{error && <p className="alert" role="alert">{error}</p>}</section>;

  const { global, overrides, effective } = settings;
  const globalLabel = (v: string) => `Ikuti global (${v})`;
  const eff = effective;
  const avail = translateAvailability({ rec, eff, provider, job });
  const info = translationFor(rec, eff.target_language);
  const active = job?.status === 'queued' || job?.status === 'running';
  const pct = Math.round((job?.progress ?? 0) * 100);
  const failed = job && (job.status === 'failed' || job.status === 'cancelled');
  const mock = !!provider && isMockChain(provider.providers);
  // Bahasa/video bisa baru saja berganti sebelum manifest lama dibersihkan pemanggil.
  const translation = givenTranslation && givenTranslation.video_id === rec.id && givenTranslation.target_language === eff.target_language ? givenTranslation : null;
  const mockResult = !!info && effectiveRefs(info.providers, info.provider).some(isMockRef);
  const mixed = translation ? mixedProvenanceNote(translationProvenance(translation)) : null;

  const transSel = overrides.translation_enabled == null ? FOLLOW : overrides.translation_enabled ? 'on' : 'off';
  const globalEffective = applyOverrides(global, null);

  return (
    <section className="tr-panel" aria-label="Terjemahan">
      <div className="tp-head">
        <span>
          <strong>Terjemahan</strong> ·{' '}
          {eff.translation_enabled ? `${sourceLabel(eff.source_language)} → ${languageLabel(eff.target_language)}` : 'dimatikan untuk video ini'}
          {hasOverrides(overrides) && <span className="chip" data-status="custom"> pengaturan khusus video</span>}
        </span>
        {hasOverrides(overrides) && (
          <button className="btn" disabled={saving} onClick={() => onSave({ translation_enabled: null, dubbing_enabled: null, source_language: null, target_language: null, subtitle_mode: null })}>
            Ikuti global
          </button>
        )}
      </div>

      <div className="tr-grid">
        <label htmlFor="tr-enabled">Terjemahan</label>
        <select
          id="tr-enabled"
          value={transSel}
          disabled={saving}
          onChange={(e) => onSave(setOverride(overrides, 'translation_enabled', e.target.value === FOLLOW ? null : e.target.value === 'on'))}
        >
          <option value={FOLLOW}>{globalLabel(globalEffective.translation_enabled ? 'aktif' : 'mati')}</option>
          <option value="on">Aktif untuk video ini</option>
          <option value="off">Mati untuk video ini</option>
        </select>

        <label htmlFor="tr-source">Bahasa sumber</label>
        <select
          id="tr-source"
          value={overrides.source_language ?? FOLLOW}
          disabled={saving}
          onChange={(e) => onSave(setOverride(overrides, 'source_language', e.target.value === FOLLOW ? null : e.target.value))}
        >
          <option value={FOLLOW}>{globalLabel(sourceLabel(global.source_language))}</option>
          {SOURCE_LANGUAGES.map((l) => (
            <option key={l.code} value={l.code}>
              {l.label}
            </option>
          ))}
        </select>

        <label htmlFor="tr-target">Bahasa tujuan</label>
        <select
          id="tr-target"
          value={overrides.target_language ?? FOLLOW}
          disabled={saving}
          onChange={(e) => onSave(setOverride(overrides, 'target_language', e.target.value === FOLLOW ? null : e.target.value))}
        >
          <option value={FOLLOW}>{globalLabel(languageLabel(global.target_language))}</option>
          {LANGUAGES.map((l) => (
            <option key={l.code} value={l.code}>
              {l.label}
            </option>
          ))}
        </select>

        <label htmlFor="tr-mode">Subtitle</label>
        <select
          id="tr-mode"
          value={overrides.subtitle_mode ?? FOLLOW}
          disabled={saving}
          onChange={(e) => onSave(setOverride(overrides, 'subtitle_mode', e.target.value === FOLLOW ? null : (e.target.value as SubtitleMode)))}
        >
          <option value={FOLLOW}>{globalLabel(SUBTITLE_MODES.find((m) => m.value === global.subtitle_mode)?.label ?? global.subtitle_mode)}</option>
          {SUBTITLE_MODES.map((m) => (
            <option key={m.value} value={m.value}>
              {m.label}
            </option>
          ))}
        </select>
      </div>
      {!eff.translation_enabled && (overrides.subtitle_mode === 'translated' || overrides.subtitle_mode === 'both' || global.subtitle_mode === 'translated' || global.subtitle_mode === 'both') && (
        <p className="muted">Selama terjemahan mati, subtitle yang tampil adalah subtitle asli.</p>
      )}

      {mock && (
        <p className="alert" role="status">
          Provider yang aktif adalah <strong>tiruan</strong> (untuk uji coba). Hasilnya bukan terjemahan sungguhan.
        </p>
      )}
      {!mock && mockResult && (
        <p className="alert" role="status">
          Hasil terjemahan yang ada dibuat provider <strong>tiruan</strong>, jadi bukan terjemahan sungguhan.
        </p>
      )}
      {provider && hasRemote(provider.providers) && <p className="muted">Ada provider terjemahan di host lain dalam rantai: teks transkrip dikirim lewat jaringan bila provider itu yang dipakai.</p>}

      {active && job && (
        <div className="prepare" aria-live="polite">
          <span>{progressLabel(job)}</span>
          {job.status === 'running' && (
            <div className="bar" role="progressbar" aria-label="Progres terjemahan" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100}>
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
          {job.status === 'failed' ? job.error ?? 'Terjemahan gagal.' : 'Terjemahan dibatalkan.'}{' '}
          <button className="btn" onClick={() => onRetry(job.id)}>
            Coba lagi
          </button>
        </div>
      )}

      {!active && (
        <div className="tr-actions">
          <button className="btn btn-primary" disabled={!avail.canStart} onClick={onTranslate}>
            {info ? 'Terjemahkan ulang yang belum selesai' : 'Terjemahkan'}
          </button>
          {avail.reason && <span className="muted">{avail.reason}</span>}
          {avail.canStart && avail.note && <span className="muted">{avail.note}</span>}
        </div>
      )}

      {info && (
        <div className="tr-result" role="status">
          <span>
            {job?.status === 'succeeded' && !failed ? 'Selesai. ' : ''}
            {translationSummary(info, translation)}.{mixed ? ` ${mixed}` : ''}
          </span>
          <span className="tp-actions">
            <a className="btn" href={api.subtitleUrl(rec.id, 'srt', 'translated', info.target_language, info.updated_at)} download>
              SRT terjemahan
            </a>
            <a className="btn" href={api.subtitleUrl(rec.id, 'srt', 'both', info.target_language, info.updated_at)} download>
              SRT bilingual
            </a>
            <a className="btn" href={api.subtitleUrl(rec.id, 'vtt', 'both', info.target_language, info.updated_at)} download>
              VTT bilingual
            </a>
            {confirming ? (
              <>
                <button
                  className="btn btn-danger"
                  onClick={() => {
                    setConfirming(false);
                    onDelete(info.target_language);
                  }}
                >
                  Ya, hapus terjemahan
                </button>
                <button className="btn" onClick={() => setConfirming(false)}>
                  Batal
                </button>
              </>
            ) : (
              <button className="btn" onClick={() => setConfirming(true)}>
                Hapus terjemahan
              </button>
            )}
          </span>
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
