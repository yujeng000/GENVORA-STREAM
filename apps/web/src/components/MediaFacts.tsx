import { formatBytes, formatDate, formatDuration, resolutionLabel } from '../lib/format';
import { hostOf } from '../lib/jobs';
import type { MediaRecord } from '../types';

export function MediaFacts({ rec }: { rec: MediaRecord }) {
  const audio = rec.info.audio.map((a) => a.codec).join(', ') || 'tanpa audio';
  const rows: [string, string][] = [
    ['Durasi', formatDuration(rec.info.duration_secs)],
    ['Resolusi', resolutionLabel(rec.info.video.width, rec.info.video.height)],
    ['Codec', `${rec.info.video.codec} / ${audio}`],
    ['Ukuran', formatBytes(rec.size_bytes)],
    [rec.source_url ? 'Diimpor' : 'Diunggah', formatDate(rec.created_at)],
  ];
  if (rec.source_url) rows.push(['Sumber', hostOf(rec.source_url) || rec.source_url]);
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
