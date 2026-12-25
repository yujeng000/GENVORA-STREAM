import { useState } from 'react';
import { formatDuration, resolutionLabel } from '../lib/format';
import { api } from '../services/api';
import type { MediaRecord } from '../types';
import { Icon } from './Icon';

/**
 * Thumbnail frame asli video dari backend (v0.14.0). Bila frame tidak dapat
 * diambil (video lama rusak/ffmpeg gagal), fallback jujur tile ikon +
 * resolusi + durasi — bukan gambar stok. Dekoratif: judul video di
 * sebelahnya yang menjadi nama tautan.
 */
export function MediaThumb({ rec, className }: { rec: MediaRecord; className?: string }) {
  const [failed, setFailed] = useState(false);
  return (
    <span className={className ? `media-tile ${className}` : 'media-tile'} aria-hidden="true" data-thumb={failed ? 'fallback' : 'frame'}>
      {!failed && <img src={api.thumbnailUrl(rec.id)} alt="" loading="lazy" onError={() => setFailed(true)} />}
      {failed && <Icon name="film" />}
      <small>{resolutionLabel(rec.info.video.width, rec.info.video.height)}</small>
      <em>{formatDuration(rec.info.duration_secs)}</em>
    </span>
  );
}
