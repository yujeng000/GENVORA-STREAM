import { formatBytes, formatDate, formatDuration, resolutionLabel } from '../lib/format';
import type { MediaRecord } from '../types';

export function MediaFacts({ rec }: { rec: MediaRecord }) {
  const audio = rec.info.audio.map((a) => a.codec).join(', ') || 'tanpa audio';
  const rows: [string, string][] = [
    ['Durasi', formatDuration(rec.info.duration_secs)],
    ['Resolusi', resolutionLabel(rec.info.video.width, rec.info.video.height)],
    ['Codec', `${rec.info.video.codec} / ${audio}`],
    ['Ukuran', formatBytes(rec.size_bytes)],
    ['Diunggah', formatDate(rec.created_at)],
  ];
  return (
    <dl className="facts">
      {rows.map(([k, v]) => (
        <div key={k}>
          <dt>{k}</dt>
          <dd>{v}</dd>
        </div>
      ))}
    </dl>
  );
}
