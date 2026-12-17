import { useMemo } from 'react';
import { useOptions } from '../hooks/useOptions';
import { languageLabel, SUBTITLE_MODES } from '../lib/options';
import { Switch } from './Switch';

type Tone = 'source' | 'translate';

/** Gelombang dekoratif yang deterministik (tidak berubah antar render). */
function useBars(seed: number, n = 72): number[] {
  return useMemo(() => {
    let s = seed;
    return Array.from({ length: n }, (_, i) => {
      s = (s * 1664525 + 1013904223) % 4294967296;
      const envelope = 0.45 + 0.55 * Math.abs(Math.sin(i / 7 + seed));
      return Math.round(18 + (s / 4294967296) * 82 * envelope);
    });
  }, [seed, n]);
}

interface LaneProps {
  tone: Tone;
  seed: number;
  title: string;
  status: string;
  hint?: string;
  on: boolean;
  locked?: boolean;
  disabled?: boolean;
  onToggle?: (next: boolean) => void;
}

function Lane({ tone, seed, title, status, hint, on, locked, disabled, onToggle }: LaneProps) {
  const bars = useBars(seed);
  return (
    <div className={`lane lane-${tone}`} data-on={on} data-muted={!on}>
      <div className="lane-head">
        <Switch
          checked={on}
          label={`${title}: ${on ? 'aktif' : 'mati'}`}
          disabled={locked || disabled}
          onChange={(v) => onToggle?.(v)}
        />
        <div className="lane-title">
          <strong>{title}</strong>
          <span>{status}</span>
        </div>
      </div>
      <div className="lane-wave" aria-hidden="true">
        {bars.map((h, i) => (
          <i key={i} style={{ height: `${h}%` }} />
        ))}
      </div>
      {hint && <p className="lane-hint">{hint}</p>}
    </div>
  );
}

const MODE_LABEL = { original: 'Audio asli', subtitled: 'Subtitle terjemahan' } as const;

export function TrackLanes() {
  const { options, effective, update, error } = useOptions();
  const lang = languageLabel(options.target_language);
  const subLabel = SUBTITLE_MODES.find((m) => m.value === effective.subtitle_mode)?.label ?? '';

  return (
    <section className="lanes" aria-label="Jalur pemrosesan">
      <Lane tone="source" seed={3} title="Audio asli" status="Selalu aktif" on locked />
      <Lane
        tone="translate"
        seed={11}
        title="Terjemahan"
        status={options.translation_enabled ? `Ke ${lang} · ${subLabel}` : 'Dimatikan'}
        on={options.translation_enabled}
        onToggle={(v) => update({ translation_enabled: v })}
      />
      <footer className="lanes-foot">
        <span>
          Mode putar: <strong>{MODE_LABEL[effective.playback_mode]}</strong>
        </span>
        <span className="muted">Terjemahan dibuat per video di halaman tontonan, dari hasil transkripsi.</span>
      </footer>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
