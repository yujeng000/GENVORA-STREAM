import { FormEvent, useEffect, useState } from 'react';
import { Player } from '../components/Player';
import { TrackLanes } from '../components/TrackLanes';
import { api } from '../services/api';
import type { SourceKind } from '../types';

interface Active {
  url: string;
  kind: SourceKind;
  title?: string | null;
  note?: string | null;
}

export function Streaming() {
  const [url, setUrl] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [active, setActive] = useState<Active | null>(null);
  const [ytdlp, setYtdlp] = useState(false);
  const [fallback, setFallback] = useState<Active | null>(null);

  useEffect(() => {
    api.health().then((h) => setYtdlp(h.features.ytdlp)).catch(() => undefined);
  }, []);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    setFallback(null);
    try {
      const r = await api.validateSource(url);
      if (!r.ok || !r.normalized_url || !r.kind) {
        setActive(null);
        setError(r.reason ?? 'URL tidak dapat digunakan.');
      } else if (r.kind === 'unknown' && ytdlp) {
        // Bukan file/HLS langsung: coba ekstrak lewat yt-dlp (opt-in di server).
        const direct: Active = { url: r.normalized_url, kind: 'unknown' };
        try {
          const x = await api.resolveSource(r.normalized_url);
          setActive({ url: x.stream_url, kind: x.kind, title: x.title, note: x.note });
        } catch (err) {
          setActive(null);
          setFallback(direct);
          setError((err as Error).message);
        }
      } else {
        setActive({ url: r.normalized_url, kind: r.kind });
      }
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <h1>Streaming online</h1>
      <p className="lead">Tempel tautan langsung ke file video (MP4, WebM) atau playlist HLS (.m3u8).{ytdlp ? ' Tautan halaman web juga dicoba diekstrak lewat yt-dlp.' : ''}</p>

      <form className="url-form" onSubmit={submit}>
        <label htmlFor="url">Tautan video</label>
        <div className="url-row">
          <input id="url" type="url" required placeholder="https://contoh.com/video.mp4" value={url} onChange={(e) => setUrl(e.target.value)} />
          <button className="btn btn-primary" disabled={busy}>
            {busy ? 'Memeriksa…' : 'Periksa & putar'}
          </button>
        </div>
      </form>
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}

      {fallback && (
        <button className="btn" onClick={() => { setActive(fallback); setError(null); setFallback(null); }}>
          Coba putar tautan ini langsung
        </button>
      )}

      {active && (
        <>
          {active.title && <h2>{active.title}</h2>}
          {active.note && <p className="alert">{active.note}</p>}
          <Player src={active.url} kind={active.kind === 'hls' ? 'hls' : 'direct'} />
          {active.kind === 'unknown' && (
            <p className="muted">Jenis tautan tidak dikenali dari ekstensinya; dicoba diputar sebagai video langsung.</p>
          )}
          <TrackLanes />
        </>
      )}
      <p className="muted note">
        Hanya untuk konten yang Anda berhak akses; DRM dan login tidak dilewati. TeraBox belum didukung (bergantung pada metode akses yang sah).
      </p>
    </>
  );
}
