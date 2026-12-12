import { FormEvent, useEffect, useState } from 'react';
import { ImportStatus } from '../components/ImportStatus';
import { Player } from '../components/Player';
import { TrackLanes } from '../components/TrackLanes';
import { useJobs } from '../hooks/useJobs';
import { api } from '../services/api';
import type { Health, SourceKind } from '../types';

interface Active {
  url: string;
  kind: SourceKind;
  title?: string | null;
  note?: string | null;
}

export function Streaming() {
  const { importUrl } = useJobs();
  const [url, setUrl] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [active, setActive] = useState<Active | null>(null);
  const [features, setFeatures] = useState<Health['features'] | null>(null);
  const [fallback, setFallback] = useState<Active | null>(null);
  const [rights, setRights] = useState(false);
  const [importJob, setImportJob] = useState<string | null>(null);
  const [importError, setImportError] = useState<string | null>(null);

  useEffect(() => {
    api.health().then((h) => setFeatures(h.features)).catch(() => undefined);
  }, []);
  const ytdlp = features?.ytdlp ?? false;
  const canImport = ytdlp && (features?.ytdlp_installed ?? false);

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

  async function startImport() {
    setImportError(null);
    try {
      setImportJob((await importUrl(url)).id);
    } catch (err) {
      setImportError((err as Error).message);
    }
  }

  return (
    <>
      <h1>Streaming online</h1>
      <p className="lead">Tempel tautan langsung ke file video (MP4, WebM) atau playlist HLS (.m3u8) untuk ditonton. Untuk transkripsi dan terjemahan, impor videonya ke Pustaka.</p>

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
          {active.kind === 'unknown' && <p className="muted">Jenis tautan tidak dikenali dari ekstensinya; dicoba diputar sebagai video langsung.</p>}
          <TrackLanes />
        </>
      )}

      <section className="block import-box" aria-label="Impor ke Pustaka">
        <h2>Impor ke Pustaka</h2>
        <p className="muted">
          Server mengunduh videonya (suara dan gambar digabung) lalu menyimpannya seperti video yang diunggah, sehingga bisa dikonversi, ditranskripsi, dan nanti diterjemahkan.
        </p>
        {!ytdlp && (
          <p className="muted">
            Fitur ini mati. Pasang <code>yt-dlp</code> lalu jalankan backend dengan <code>GENVORA_YTDLP_ENABLED=1</code>.
          </p>
        )}
        {ytdlp && !canImport && (
          <p className="alert" role="alert">
            Impor diaktifkan tetapi <code>yt-dlp</code> tidak ditemukan di komputer server. Pasang yt-dlp (mis. <code>pip install yt-dlp</code>) lalu muat ulang.
          </p>
        )}
        {ytdlp && (
          <>
            <label className="check">
              <input type="checkbox" checked={rights} onChange={(e) => setRights(e.target.checked)} />
              <span>
                Saya berhak mengunduh video ini (milik saya, berlisensi bebas, atau diizinkan oleh pemiliknya). Mengunduh dari beberapa situs dapat melanggar ketentuan layanan mereka.
              </span>
            </label>
            <button className="btn btn-primary" disabled={!canImport || !rights || !url.trim()} onClick={() => void startImport()}>
              Impor ke Pustaka
            </button>
          </>
        )}
        {importError && (
          <p className="alert" role="alert">
            {importError}
          </p>
        )}
        {importJob && <ImportStatus jobId={importJob} />}
      </section>

      <p className="muted note">DRM dan login tidak dilewati. TeraBox belum didukung (bergantung pada metode akses yang sah).</p>
    </>
  );
}
