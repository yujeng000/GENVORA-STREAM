import { RefObject, useEffect, useRef, useState } from 'react';

export interface SubtitleTrack {
  src: string;
  lang: string;
  label: string;
}

interface Props {
  src: string;
  kind?: 'direct' | 'hls';
  /** Subtitle WebVTT yang ditampilkan di atas video (bila ada). */
  subtitle?: SubtitleTrack | null;
  videoRef?: RefObject<HTMLVideoElement>;
  /** Poster frame asli video lokal (v0.14.0); kosong untuk tautan luar. */
  poster?: string;
  onTime?: (seconds: number) => void;
}

export function Player({ src, kind = 'direct', subtitle, videoRef, onTime, poster }: Props) {
  const own = useRef<HTMLVideoElement>(null);
  const ref = videoRef ?? own;
  const [error, setError] = useState<string | null>(null);
  const relayed = src.startsWith('/api/relay/');

  useEffect(() => {
    const video = ref.current;
    if (!video) return;
    setError(null);
    let hls: { destroy: () => void } | undefined;
    let cancelled = false;

    if (kind === 'hls' && !video.canPlayType('application/vnd.apple.mpegurl')) {
      import('hls.js').then(({ default: Hls }) => {
        if (cancelled) return;
        if (!Hls.isSupported()) {
          setError('Browser ini tidak mendukung pemutaran HLS.');
          return;
        }
        const h = new Hls();
        hls = h;
        h.on(Hls.Events.ERROR, (_e, data) => {
          if (data.fatal) setError(relayed ? 'Stream HLS gagal dimuat lewat relay. Tautan mungkin sudah kedaluwarsa, atau sumber menolak akses (Referer, login, atau pembatasan IP).' : 'Stream HLS gagal dimuat. Server sumber mungkin memblokir akses dari situs ini (CORS) atau tautan sudah kedaluwarsa. Coba aktifkan relay server (GENVORA_RELAY_ENABLED=1).');
        });
        h.loadSource(src);
        h.attachMedia(video);
      });
    } else {
      video.src = src;
    }
    return () => {
      cancelled = true;
      hls?.destroy();
      video.removeAttribute('src');
      video.load();
    };
  }, [src, kind, ref, relayed]);

  return (
    <div className="stage">
      <video
        ref={ref}
        controls
        playsInline
        preload="metadata"
        poster={poster}
        crossOrigin={undefined}
        onTimeUpdate={(e) => onTime?.(e.currentTarget.currentTime)}
        onError={() => kind === 'direct' && setError(relayed ? 'Video tidak dapat diputar lewat relay. Format atau codec-nya mungkin tidak didukung, atau sumber menolak akses.' : 'Video tidak dapat diputar di browser ini. Format atau codec-nya mungkin tidak didukung, atau tautan tidak dapat diakses.')}
      >
        {subtitle && <track key={subtitle.src} kind="subtitles" src={subtitle.src} srcLang={subtitle.lang} label={subtitle.label} default />}
      </video>
      {error && (
        <p className="alert stage-alert" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
