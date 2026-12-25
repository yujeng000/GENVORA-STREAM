import { useId } from 'react';
import type { OrbPhase } from '../lib/dashboard';
import type { JobKind } from '../types';
import { Icon, type IconName } from './Icon';

/** Ikon per jenis job; label teksnya tetap datang dari `KIND_LABEL`/`progressLabel`. */
export const JOB_ICON: Record<JobKind, IconName> = {
  prepare_playback: 'film',
  transcribe: 'transcribe',
  import_url: 'download',
  translate: 'translate',
  import_cloud: 'download',
  trim_video: 'scissors',
};

interface OrbProps {
  /** Keadaan turunan dari job nyata; orb tidak mengambil data sendiri. */
  phase?: OrbPhase;
  kind?: JobKind | null;
  /** Persen backend untuk cincin progres; null/tidak diisi berarti tanpa cincin persen. */
  percent?: number | null;
  live?: boolean;
  variant?: 'hero' | 'brand' | 'small';
}

const RING_R = 80;
const RING_C = 2 * Math.PI * RING_R;

/**
 * Orb kaca biru neon CSS/SVG inline: bola, cincin orbit, partikel, ikon
 * status generik mengikuti job nyata, dan alas bercahaya seperti
 * referensi, tanpa gambar atau aset eksternal.
 * Seluruhnya dekoratif — status yang dapat dibaca selalu teks di sebelahnya,
 * dan `role=progressbar` diletakkan panel Proses Aktif, bukan di sini.
 */
export function Orb({ phase = 'idle', kind = null, percent = null, live = true, variant = 'hero' }: OrbProps) {
  const uid = useId().replace(/[^a-zA-Z0-9]/g, '');
  const icon: IconName =
    phase === 'succeeded' ? 'check' : phase === 'failed' ? 'alert' : phase === 'cancelled' ? 'close' : (phase === 'running' || phase === 'queued') && kind ? JOB_ICON[kind] : 'play';
  return (
    <div className={`orb orb-${variant}`} data-phase={phase} data-kind={kind ?? undefined} data-live={live} aria-hidden="true">
      <svg className="orb-svg" viewBox="0 0 220 220" focusable="false">
        <defs>
          <radialGradient id={`orb-glass-${uid}`} cx="34%" cy="26%" r="82%">
            <stop offset="0%" stopColor="#e0f2fe" stopOpacity="0.95" />
            <stop offset="22%" stopColor="#38bdf8" stopOpacity="0.72" />
            <stop offset="48%" stopColor="#1e40af" stopOpacity="0.82" />
            <stop offset="78%" stopColor="#0a1f44" stopOpacity="0.96" />
            <stop offset="100%" stopColor="#050914" />
          </radialGradient>
          <radialGradient id={`orb-halo-${uid}`} cx="50%" cy="50%" r="50%">
            <stop offset="0%" stopColor="#38bdf8" stopOpacity="0.42" />
            <stop offset="55%" stopColor="#2563eb" stopOpacity="0.16" />
            <stop offset="100%" stopColor="#2563eb" stopOpacity="0" />
          </radialGradient>
          <linearGradient id={`orb-orbit-${uid}`} x1="0%" y1="0%" x2="100%" y2="0%">
            <stop offset="0%" stopColor="#22d3ee" stopOpacity="0.1" />
            <stop offset="45%" stopColor="#67e8f9" />
            <stop offset="100%" stopColor="#38bdf8" stopOpacity="0.15" />
          </linearGradient>
          <clipPath id={`orb-clip-${uid}`}>
            <circle cx="110" cy="102" r="66" />
          </clipPath>
        </defs>

        <circle className="orb-halo" cx="110" cy="102" r="104" fill={`url(#orb-halo-${uid})`} />

        <g className="orb-particles" fill="#a5f3fc">
          <circle cx="24" cy="52" r="1.8" />
          <circle cx="48" cy="22" r="1.3" />
          <circle cx="182" cy="34" r="1.7" />
          <circle cx="201" cy="84" r="1.2" />
          <circle cx="16" cy="128" r="1.3" />
          <circle cx="172" cy="160" r="1.5" />
          <circle cx="66" cy="8" r="1.1" />
          <circle cx="140" cy="16" r="1.4" />
        </g>

        <g className="orb-orbits orb-orbits-back" fill="none">
          <ellipse cx="110" cy="104" rx="100" ry="34" transform="rotate(22 110 104)" stroke="#22d3ee" strokeOpacity="0.4" strokeWidth="1.4" />
          <ellipse cx="110" cy="102" rx="92" ry="92" stroke="#38bdf8" strokeOpacity="0.14" strokeDasharray="2 7" />
        </g>

        <circle className="orb-sphere" cx="110" cy="102" r="66" fill={`url(#orb-glass-${uid})`} stroke="#7dd3fc" strokeOpacity="0.75" strokeWidth="1.6" />
        <g clipPath={`url(#orb-clip-${uid})`} fill="none" stroke="#bae6fd" strokeOpacity="0.34">
          <ellipse cx="110" cy="102" rx="24" ry="66" />
          <ellipse cx="110" cy="102" rx="48" ry="66" />
          <ellipse cx="110" cy="102" rx="66" ry="20" />
          <ellipse cx="110" cy="102" rx="66" ry="44" />
          <path d="M44 76c22 12 44 18 66 18s44-6 66-18M44 132c22-12 44-18 66-18s44 6 66 18" />
        </g>
        <g clipPath={`url(#orb-clip-${uid})`}>
          <ellipse cx="82" cy="62" rx="30" ry="14" transform="rotate(-32 82 62)" fill="#eaf4ff" opacity="0.5" />
          <ellipse cx="128" cy="158" rx="42" ry="12" fill="#38bdf8" opacity="0.28" />
          <circle cx="72" cy="56" r="5" fill="#ffffff" opacity="0.85" />
        </g>

        {percent !== null && (
          <g className="orb-ring" fill="none" strokeWidth="5" strokeLinecap="round">
            <circle cx="110" cy="102" r={RING_R} stroke="#12315e" />
            <circle
              className="orb-ring-value"
              cx="110"
              cy="102"
              r={RING_R}
              stroke="#38bdf8"
              strokeDasharray={RING_C}
              strokeDashoffset={RING_C * (1 - Math.min(100, Math.max(0, percent)) / 100)}
              transform="rotate(-90 110 102)"
            />
          </g>
        )}

        <g className="orb-orbits orb-orbits-front" fill="none">
          <ellipse cx="110" cy="106" rx="104" ry="29" transform="rotate(-17 110 106)" stroke={`url(#orb-orbit-${uid})`} strokeWidth="2.6" />
          <circle className="orb-satellite" cx="202" cy="76" r="4" fill="#67e8f9" stroke="none" />
          <circle cx="24" cy="140" r="2.6" fill="#38bdf8" stroke="none" />
        </g>

        {phase === 'running' && kind === 'transcribe' && (
          // Gelombang dekoratif saat transkripsi berjalan; bukan analisis
          // audio langsung — label teks panel yang menyatakan pekerjaannya.
          <g className="orb-wave" stroke="#a5f3fc" strokeWidth="3" strokeLinecap="round">
            <path d="M76 102v-8M88 102V88M100 102V80M112 102V76M124 102V84M136 102v-10M148 102v-6" />
          </g>
        )}
        {phase === 'running' && kind === 'translate' && (
          <g className="orb-flow" fill="#67e8f9">
            <circle cx="58" cy="84" r="2.6" />
            <circle cx="82" cy="72" r="2" />
            <circle cx="110" cy="66" r="2.8" />
            <circle cx="138" cy="72" r="2" />
            <circle cx="162" cy="84" r="2.6" />
          </g>
        )}

        <g className="orb-pedestal" fill="none" stroke="#38bdf8">
          <ellipse cx="110" cy="198" rx="72" ry="10" strokeOpacity="0.28" />
          <ellipse cx="110" cy="198" rx="52" ry="7.5" strokeOpacity="0.55" />
          <ellipse cx="110" cy="198" rx="30" ry="4.5" fill="#38bdf8" fillOpacity="0.22" strokeOpacity="0.9" />
        </g>
      </svg>
      <span className="orb-core">
        <Icon name={icon} />
      </span>
    </div>
  );
}

/**
 * Latar Biru Neon Antariksa seluruh aplikasi: gelombang cahaya dan serpihan orbit
 * SVG inline beropasitas rendah. Tetap, tidak menangkap klik, dan tidak
 * menjadi permukaan teks — panel glass di atasnya cukup buram untuk kontras.
 */
export function BotanicalBackdrop() {
  return (
    <svg className="backdrop" viewBox="0 0 1440 900" preserveAspectRatio="xMidYMid slice" aria-hidden="true" focusable="false">
      <defs>
        <linearGradient id="backdrop-wave" x1="0%" y1="0%" x2="100%" y2="0%">
          <stop offset="0%" stopColor="#1e40af" stopOpacity="0" />
          <stop offset="35%" stopColor="#38bdf8" stopOpacity="0.55" />
          <stop offset="65%" stopColor="#67e8f9" stopOpacity="0.35" />
          <stop offset="100%" stopColor="#1e40af" stopOpacity="0" />
        </linearGradient>
        <path id="backdrop-shard" d="M0 0C34-8 62 4 78 34 48 40 16 28 0 0Z" />
      </defs>
      <g fill="none" stroke="url(#backdrop-wave)" strokeLinecap="round">
        <path className="backdrop-flow" d="M-40 300C180 210 300 380 520 300S900 160 1120 250s300 60 380-10" strokeWidth="2" opacity="0.5" />
        <path className="backdrop-flow" d="M-40 340C200 250 330 420 560 330S930 200 1150 290s280 50 350-20" strokeWidth="1.4" opacity="0.35" />
        <path className="backdrop-flow" d="M-40 760C220 660 380 830 640 740S1040 600 1280 690s220 40 240 20" strokeWidth="2.2" opacity="0.45" />
        <path className="backdrop-flow" d="M-40 810C240 720 420 880 680 790S1080 660 1300 740s200 30 220 10" strokeWidth="1.3" opacity="0.3" />
        <path d="M1050-20C1120 120 1040 220 1140 340" strokeWidth="1.2" opacity="0.25" />
      </g>
      <g fill="#1e3a8a" opacity="0.32">
        <use href="#backdrop-shard" transform="translate(1280 18) rotate(24) scale(1.6)" />
        <use href="#backdrop-shard" transform="translate(1370 90) rotate(72) scale(1.2)" />
        <use href="#backdrop-shard" transform="translate(1210 64) rotate(-12)" />
        <use href="#backdrop-shard" transform="translate(30 830) rotate(-140) scale(1.5)" />
        <use href="#backdrop-shard" transform="translate(120 880) rotate(-96) scale(1.1)" />
        <use href="#backdrop-shard" transform="translate(1400 820) rotate(160) scale(1.3)" />
      </g>
      <g fill="#a5f3fc">
        <circle cx="360" cy="120" r="1.8" opacity="0.7" />
        <circle cx="720" cy="70" r="1.4" opacity="0.5" />
        <circle cx="1040" cy="150" r="1.8" opacity="0.6" />
        <circle cx="540" cy="820" r="1.5" opacity="0.5" />
        <circle cx="1240" cy="560" r="1.4" opacity="0.45" />
        <circle cx="180" cy="520" r="1.5" opacity="0.5" />
      </g>
    </svg>
  );
}
