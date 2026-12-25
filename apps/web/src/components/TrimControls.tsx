import { useEffect, useState } from 'react';
import { formatClockMs, parseClockInput, TRIM_MODES, TRIM_MODE_LABEL, validateTrimRange } from '../lib/trim';
import type { TrimMode } from '../types';
import { Icon } from './Icon';

interface RangeProps {
  durationMs: number | null;
  startMs: number;
  endMs: number;
  onRange: (startMs: number, endMs: number) => void;
  currentTimeMs: () => number | null;
  onPlaySegment: () => void;
  previewAvailable: boolean;
  disabled?: boolean;
  idPrefix: string;
}

/** Geseran garis waktu + ketik waktu + ambil waktu sekarang + putar potongan. */
export function TrimRangeControls({ durationMs, startMs, endMs, onRange, currentTimeMs, onPlaySegment, previewAvailable, disabled = false, idPrefix }: RangeProps) {
  const [startText, setStartText] = useState(formatClockMs(startMs));
  const [endText, setEndText] = useState(formatClockMs(endMs));
  const [textError, setTextError] = useState<string | null>(null);

  useEffect(() => setStartText(formatClockMs(startMs)), [startMs]);
  useEffect(() => setEndText(formatClockMs(endMs)), [endMs]);

  const error = textError ?? validateTrimRange(startMs, endMs, durationMs);
  const max = durationMs && durationMs > 0 ? durationMs : Math.max(endMs, 1000);

  function commit(which: 'start' | 'end', raw: string) {
    const parsed = parseClockInput(raw);
    if (parsed === null) {
      setTextError('Ketik waktu sebagai mm:ss atau jj:mm:ss, misalnya 10:00 atau 1:05:00.');
      return;
    }
    setTextError(null);
    if (which === 'start') onRange(parsed, endMs);
    else onRange(startMs, parsed);
  }

  function takeNow(which: 'start' | 'end') {
    const now = currentTimeMs();
    if (now === null) return;
    setTextError(null);
    if (which === 'start') onRange(Math.round(now), endMs);
    else onRange(startMs, Math.round(now));
  }

  return (
    <div className="trim-controls">
      <p className="trim-summary" aria-live="polite">
        Potongan <strong>{formatClockMs(Math.max(0, endMs - startMs))}</strong>
        {durationMs ? <> dari video {formatClockMs(durationMs)}</> : <> · durasi video belum terbaca browser, server akan memvalidasi</>}
        {' '}({formatClockMs(startMs)}–{formatClockMs(endMs)})
      </p>
      <div className="trim-grid">
        <div className="trim-bound">
          <label htmlFor={`${idPrefix}-start-range`}>Mulai</label>
          <input
            id={`${idPrefix}-start-range`}
            type="range"
            min={0}
            max={max}
            step={100}
            value={Math.min(startMs, max)}
            disabled={disabled || !durationMs}
            onChange={(e) => onRange(Number(e.target.value), endMs)}
          />
          <div className="trim-time-row">
            <label className="sr-only" htmlFor={`${idPrefix}-start-text`}>Waktu mulai, mm:ss atau jj:mm:ss</label>
            <input
              id={`${idPrefix}-start-text`}
              type="text"
              inputMode="numeric"
              value={startText}
              disabled={disabled}
              onChange={(e) => setStartText(e.target.value)}
              onBlur={(e) => commit('start', e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && commit('start', (e.target as HTMLInputElement).value)}
            />
            <button type="button" className="btn" disabled={disabled || !previewAvailable} onClick={() => takeNow('start')}>
              Ambil waktu sekarang
            </button>
          </div>
        </div>
        <div className="trim-bound">
          <label htmlFor={`${idPrefix}-end-range`}>Selesai</label>
          <input
            id={`${idPrefix}-end-range`}
            type="range"
            min={0}
            max={max}
            step={100}
            value={Math.min(endMs, max)}
            disabled={disabled || !durationMs}
            onChange={(e) => onRange(startMs, Number(e.target.value))}
          />
          <div className="trim-time-row">
            <label className="sr-only" htmlFor={`${idPrefix}-end-text`}>Waktu selesai, mm:ss atau jj:mm:ss</label>
            <input
              id={`${idPrefix}-end-text`}
              type="text"
              inputMode="numeric"
              value={endText}
              disabled={disabled}
              onChange={(e) => setEndText(e.target.value)}
              onBlur={(e) => commit('end', e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && commit('end', (e.target as HTMLInputElement).value)}
            />
            <button type="button" className="btn" disabled={disabled || !previewAvailable} onClick={() => takeNow('end')}>
              Ambil waktu sekarang
            </button>
          </div>
        </div>
      </div>
      <div className="trim-actions">
        <button type="button" className="btn" disabled={disabled || !previewAvailable || !!error} onClick={onPlaySegment}>
          <Icon name="play" /> Putar potongan
        </button>
        {!previewAvailable && <span className="muted">Pratinjau tidak tersedia; ketik waktu manual tetap dapat dipakai.</span>}
      </div>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

interface ModeProps {
  mode: TrimMode;
  onMode: (mode: TrimMode) => void;
  targetLanguage: string;
  hasAudio: boolean | null;
  disabled?: boolean;
  name: string;
}

export function TrimModePicker({ mode, onMode, targetLanguage, hasAudio, disabled = false, name }: ModeProps) {
  return (
    <fieldset className="trim-modes" disabled={disabled}>
      <legend>Proses sesudah potong</legend>
      {TRIM_MODES.map((m) => {
        const needsAudio = m !== 'trim_only';
        const unavailable = needsAudio && hasAudio === false;
        return (
          <label key={m} className="trim-mode">
            <input type="radio" name={name} value={m} checked={mode === m} disabled={unavailable} onChange={() => onMode(m)} />
            <span>
              <strong>{TRIM_MODE_LABEL[m]}</strong>
              <small className="muted">
                {m === 'trim_only' && 'Hanya berkas potongan yang disimpan.'}
                {m === 'trim_transcribe' && 'Hanya potongan yang ditranskripsi.'}
                {m === 'trim_transcribe_translate' && `Hanya potongan yang ditranskripsi lalu diterjemahkan ke ${targetLanguage}.`}
                {unavailable && ' Video ini tidak memiliki track audio.'}
              </small>
            </span>
          </label>
        );
      })}
    </fieldset>
  );
}

export function TrimStorageWarning() {
  return (
    <p className="trim-warning" role="note">
      <strong>Simpan potongan saja:</strong> video asli hanya sementara di GenVora dan dihapus otomatis sesudah potongan berhasil dibuat dan
      terverifikasi. File asli di komputer Anda tidak dihapus. Bila rentang ternyata salah sesudah potongan sukses, sumber harus diunggah ulang.
      Selama proses, ruang sementara menampung video asli dan potongan.
    </p>
  );
}
