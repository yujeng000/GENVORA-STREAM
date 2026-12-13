import { RefObject, useEffect, useRef, useState } from 'react';
import { driftCorrection } from '../lib/dubbing';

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
  /**
   * Trek audio dubbing terpisah (v0.5), sejajar timestamp video. Null/tidak ada = audio asli,
   * persis perilaku lama. File asli tidak pernah ditimpa; video hanya dibisukan selama trek ini diputar.
   */
  dubbingSrc?: string | null;
  videoRef?: RefObject<HTMLVideoElement>;
  onTime?: (seconds: number) => void;
}

export function Player({ src, kind = 'direct', subtitle, dubbingSrc, videoRef, onTime }: Props) {
  const own = useRef<HTMLVideoElement>(null);
  const ref = videoRef ?? own;
  const [error, setError] = useState<string | null>(null);
  const relayed = src.startsWith('/api/relay/');
  const audioRef = useRef<HTMLAudioElement>(null);
  const [audioError, setAudioError] = useState<string | null>(null);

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

  // Sinkronisasi trek dubbing: video adalah acuan, elemen <audio> yang mengikuti.
  useEffect(() => {
    setAudioError(null);
    const video = ref.current;
    const audio = audioRef.current;
    if (!dubbingSrc || !video || !audio) return;
    const wasMuted = video.muted;
    video.muted = true;
    audio.src = dubbingSrc;
    audio.playbackRate = video.playbackRate;
    audio.volume = video.volume;

    const seekAudio = () => {
      // Sebelum metadata dimuat, browser tetap menerima posisi ini sebagai posisi awal.
      if (Number.isFinite(video.currentTime)) audio.currentTime = video.currentTime;
    };
    const playAudio = () => {
      if (video.paused || video.ended) return;
      const at = driftCorrection(video.currentTime, audio.currentTime, 0.05);
      if (at !== null) audio.currentTime = at;
      audio.playbackRate = video.playbackRate;
      // AbortError = putar dibatalkan jeda berikutnya; penolakan lain (mis. kebijakan autoplay) dilaporkan.
      void audio.play().catch((e: Error) => e.name !== 'AbortError' && setAudioError('Audio dubbing tidak dapat diputar. Tekan putar pada video, atau kembali ke audio asli.'));
    };
    const pauseAudio = () => audio.pause();
    const onTimeUpdate = () => {
      const at = driftCorrection(video.currentTime, audio.currentTime);
      if (at !== null) audio.currentTime = at;
    };
    const onRate = () => {
      audio.playbackRate = video.playbackRate;
    };
    const onVolume = () => {
      audio.volume = video.volume;
      if (!video.muted) video.muted = true; // kontrol volume video tidak boleh menghidupkan audio asli di atas dubbing
    };
    const onLoaded = () => {
      seekAudio();
      playAudio();
    };

    const videoEvents: [string, () => void][] = [
      ['play', playAudio],
      ['playing', playAudio],
      ['pause', pauseAudio],
      ['waiting', pauseAudio],
      ['ended', pauseAudio],
      ['seeking', seekAudio],
      ['seeked', seekAudio],
      ['timeupdate', onTimeUpdate],
      ['ratechange', onRate],
      ['volumechange', onVolume],
    ];
    for (const [name, fn] of videoEvents) video.addEventListener(name, fn);
    audio.addEventListener('loadedmetadata', onLoaded);
    seekAudio();
    playAudio();

    return () => {
      for (const [name, fn] of videoEvents) video.removeEventListener(name, fn);
      audio.removeEventListener('loadedmetadata', onLoaded);
      audio.pause();
      audio.removeAttribute('src');
      audio.load();
      video.muted = wasMuted;
    };
  }, [dubbingSrc, ref]);

  return (
    <div className="stage">
      <video
        ref={ref}
        controls
        playsInline
        preload="metadata"
        crossOrigin={undefined}
        onTimeUpdate={(e) => onTime?.(e.currentTarget.currentTime)}
        onError={() => kind === 'direct' && setError(relayed ? 'Video tidak dapat diputar lewat relay. Format atau codec-nya mungkin tidak didukung, atau sumber menolak akses.' : 'Video tidak dapat diputar di browser ini. Format atau codec-nya mungkin tidak didukung, atau tautan tidak dapat diakses.')}
      >
        {subtitle && <track key={subtitle.src} kind="subtitles" src={subtitle.src} srcLang={subtitle.lang} label={subtitle.label} default />}
      </video>
      {dubbingSrc && (
        <audio ref={audioRef} preload="auto" onError={() => setAudioError('Trek audio dubbing tidak dapat dimuat. Kembali ke audio asli, atau buat ulang dubbing.')} />
      )}
      {audioError && (
        <p className="alert stage-alert" role="alert">
          {audioError}
        </p>
      )}
      {error && (
        <p className="alert stage-alert" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
