import { Link } from 'react-router-dom';
import { Switch } from '../components/Switch';
import { TrackLanes } from '../components/TrackLanes';
import { useOptions } from '../hooks/useOptions';
import { LANGUAGES, SOURCE_LANGUAGES, SUBTITLE_MODES } from '../lib/options';
import type { SubtitleMode } from '../types';

export function Settings() {
  const { options, effective, update, reset, loaded } = useOptions();
  const transOff = !options.translation_enabled;

  return (
    <>
      <h1>Pengaturan</h1>
      <p className="lead">Atur apa yang dilakukan pada video Anda. Semua pilihan tersimpan di server dan berlaku untuk pemutaran berikutnya.</p>

      <TrackLanes />

      {/* Kelompok hanya dari konfigurasi UI yang benar-benar ada; tidak ada form env atau kunci API. */}
      <section className="block form-grid" aria-label="Pemrosesan" aria-busy={!loaded}>
        <h2>Pemrosesan</h2>
        <div className="field">
          <div>
            <strong>Terjemahan</strong>
            <p className="muted">Matikan bila Anda hanya ingin menonton dengan audio dan bahasa asli.</p>
          </div>
          <Switch label="Terjemahan" checked={options.translation_enabled} onChange={(v) => update({ translation_enabled: v })} />
        </div>

        <div className="field">
          <div>
            <strong>Dubbing AI</strong>
            <p className="muted">{transOff ? 'Tidak tersedia selama terjemahan mati.' : 'Izinkan pembuatan dubbing dari hasil terjemahan. Saat menonton, audio asli tetap bisa dipilih.'}</p>
          </div>
          <Switch label="Dubbing AI" disabled={transOff} checked={options.dubbing_enabled && !transOff} onChange={(v) => update({ dubbing_enabled: v })} />
        </div>
      </section>

      <section className="block form-grid" aria-label="Bahasa dan subtitle" aria-busy={!loaded}>
        <h2>Bahasa dan subtitle</h2>
        <div className="field">
          <label htmlFor="src-lang">
            <strong>Bahasa sumber</strong>
          </label>
          <select id="src-lang" disabled={transOff} value={options.source_language} onChange={(e) => update({ source_language: e.target.value })}>
            {SOURCE_LANGUAGES.map((l) => (
              <option key={l.code} value={l.code}>
                {l.label}
              </option>
            ))}
          </select>
        </div>

        <div className="field">
          <label htmlFor="lang">
            <strong>Bahasa tujuan (default)</strong>
          </label>
          <select id="lang" disabled={transOff} value={options.target_language} onChange={(e) => update({ target_language: e.target.value })}>
            {LANGUAGES.map((l) => (
              <option key={l.code} value={l.code}>
                {l.label}
              </option>
            ))}
          </select>
        </div>

        <fieldset className="field field-radio">
          <legend>
            <strong>Subtitle</strong>
          </legend>
          {SUBTITLE_MODES.map((m) => {
            const blocked = transOff && (m.value === 'translated' || m.value === 'both');
            return (
              <label key={m.value} data-disabled={blocked}>
                <input
                  type="radio"
                  name="subtitle"
                  value={m.value}
                  disabled={blocked}
                  checked={effective.subtitle_mode === m.value}
                  onChange={() => update({ subtitle_mode: m.value as SubtitleMode })}
                />
                {m.label}
              </label>
            );
          })}
        </fieldset>

        <div>
          <button className="btn" onClick={() => void reset()}>
            Kembalikan ke bawaan
          </button>
        </div>
      </section>

      <section className="block" aria-label="Provider">
        <h2>Provider terjemahan dan TTS</h2>
        <p className="muted">
          Rantai provider, cadangan, dan kuncinya diatur di berkas <code>.env</code> backend, bukan di sini. Kesehatan dan riwayat percobaannya bisa dilihat di{' '}
          <Link to="/providers">halaman Provider</Link>.
        </p>
      </section>
    </>
  );
}
