import { FormEvent, useCallback, useEffect, useState } from 'react';
import { formatBytes, formatDuration } from '../lib/format';
import { api } from '../services/api';
import type { CloudDeviceStart, CloudItem, CloudStatus } from '../types';
import { ImportStatus } from './ImportStatus';

/**
 * Panel modul cloud (v0.10), seminimal mungkin.
 *
 * Tidak tampil sama sekali bila modul tidak dikonfigurasi di Core. Bila modul
 * berjalan tetapi kredensial resmi belum ada, statusnya dinyatakan apa
 * adanya — tidak ada form kredensial/cookie, data palsu, atau tombol yang
 * seolah bisa login. Alur fungsional (QR device code, resolve, impor ke
 * Pustaka) hanya muncul pada keadaan yang benar-benar memungkinkannya.
 * Streaming langsung tidak ditawarkan: capabilities modul menyatakannya
 * tidak ada pada tahap ini.
 */
export function CloudPanel() {
  const [status, setStatus] = useState<CloudStatus | null>(null);
  const [qr, setQr] = useState<CloudDeviceStart | null>(null);
  const [url, setUrl] = useState('');
  const [code, setCode] = useState('');
  const [item, setItem] = useState<CloudItem | null>(null);
  const [rights, setRights] = useState(false);
  const [jobId, setJobId] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      setStatus(await api.cloudStatus());
    } catch {
      setStatus(null);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    if (!qr) return;
    const timer = window.setInterval(() => {
      api
        .cloudAuthPoll()
        .then((auth) => {
          if (auth.state === 'signed_in') {
            setQr(null);
            void refresh();
          }
        })
        .catch((err: Error) => {
          setQr(null);
          setError(err.message);
        });
    }, Math.max(1, qr.interval_secs) * 1000);
    return () => window.clearInterval(timer);
  }, [qr, refresh]);

  if (!status?.configured) return null;
  const name = status.capabilities?.display_name ?? 'Cloud';
  const auth = status.auth;

  async function run(fn: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try {
      await fn();
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setBusy(false);
    }
  }

  async function resolve(e: FormEvent) {
    e.preventDefault();
    await run(async () => {
      setItem(await api.cloudResolve(url.trim(), code.trim()));
      setRights(false);
      setJobId(null);
    });
  }

  return (
    <section className="block import-box" aria-label={`Modul cloud ${name}`}>
      <h2>{name} (modul cloud)</h2>
      {!status.available && (
        <p className="alert" role="alert">
          Modul cloud tidak tersedia. {status.reason ?? ''}
        </p>
      )}
      {status.available && auth && (auth.state === 'unconfigured' || auth.state === 'unavailable') && (
        <p className="muted">
          Modul berjalan, tetapi akses resmi belum terkonfigurasi. {auth.reason ?? ''} Login, metadata, dan unduhan nyata belum dapat dipakai sampai
          kredensial sah dari layanan dikonfigurasi operator di komputer server.
        </p>
      )}
      {status.available && auth && (auth.state === 'signed_out' || auth.state === 'expired') && !qr && (
        <>
          <p className="muted">{auth.state === 'expired' ? 'Sesi sudah kedaluwarsa. ' : ''}Login resmi lewat kode QR yang dipindai aplikasi {name}.</p>
          <button className="btn btn-primary" disabled={busy} onClick={() => void run(async () => setQr(await api.cloudAuthStart()))}>
            Login {name}
          </button>
        </>
      )}
      {qr && (
        <>
          <p className="muted">Pindai kode ini dengan aplikasi {name}, lalu setujui otorisasinya. Halaman ini memeriksa sendiri sesuai interval layanan.</p>
          <img src={qr.qrcode} alt={`Kode QR login ${name}`} width={220} height={220} />
          <button className="btn" onClick={() => setQr(null)}>
            Batalkan login
          </button>
        </>
      )}
      {status.available && auth?.state === 'signed_in' && (
        <>
          <p className="muted">
            Terhubung ke {name}. Tempel tautan berbagi resmi beserta kode ekstraksinya; videonya diunduh sementara ke Pustaka, bukan diputar langsung.{' '}
            <button
              className="btn"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  await api.cloudLogout();
                  setItem(null);
                  await refresh();
                })
              }
            >
              Logout lokal
            </button>
          </p>
          <form onSubmit={resolve}>
            <label htmlFor="cloud-url">Tautan berbagi {name}</label>
            <div className="url-row">
              <input id="cloud-url" type="url" required value={url} onChange={(e) => setUrl(e.target.value)} />
              <input
                id="cloud-code"
                aria-label="Kode ekstraksi"
                placeholder="Kode ekstraksi"
                autoComplete="off"
                maxLength={4}
                value={code}
                onChange={(e) => setCode(e.target.value)}
              />
              <button className="btn btn-primary" disabled={busy}>
                {busy ? 'Memeriksa…' : 'Periksa tautan'}
              </button>
            </div>
          </form>
          {item && (
            <>
              <p>
                <strong>{item.metadata.title}</strong>{' '}
                <span className="muted">
                  · {formatBytes(item.metadata.size_bytes)}
                  {item.metadata.duration_secs ? ` · ${formatDuration(item.metadata.duration_secs)}` : ''}
                  {item.metadata.width && item.metadata.height ? ` · ${item.metadata.width}×${item.metadata.height}` : ''}
                </span>
              </p>
              <label className="check">
                <input type="checkbox" checked={rights} onChange={(e) => setRights(e.target.checked)} />
                <span>Saya berhak mengunduh video ini (milik saya, berlisensi bebas, atau diizinkan oleh pemiliknya).</span>
              </label>
              <button
                className="btn btn-primary"
                disabled={busy || !rights || !item.can_download}
                onClick={() => void run(async () => setJobId((await api.cloudImport(item.item_id, rights)).id))}
              >
                Impor ke Pustaka
              </button>
            </>
          )}
          {jobId && <ImportStatus jobId={jobId} />}
        </>
      )}
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
