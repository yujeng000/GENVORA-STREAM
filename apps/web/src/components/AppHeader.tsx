import { FormEvent, KeyboardEvent, useRef, useState } from 'react';
import { Link, useNavigate } from 'react-router-dom';
import { searchItems } from '../lib/dashboard';
import { api } from '../services/api';
import type { MediaRecord } from '../types';
import { Icon } from './Icon';

/**
 * Header v0.9: pencarian frontend yang benar-benar bekerja atas rute/fitur
 * nyata dan judul media dari API, plus status koneksi langsung SSE. Tanpa
 * notifikasi, avatar, atau tema alternatif karena backend tidak memilikinya.
 *
 * Header sengaja berada DI LUAR `<main>`: halaman Provider membuktikan tidak
 * ada form kunci API dengan menuntut `main input` berjumlah nol.
 *
 * Pola aksesibilitasnya sederhana dan utuh, bukan combobox setengah jadi:
 * satu input berlabel, hasil berupa tautan biasa yang dapat ditab, Enter
 * membuka hasil pertama, panah bawah memindah fokus ke hasil, Escape menutup.
 */
export function AppHeader({ live, active = 0 }: { live: boolean; active?: number }) {
  const [query, setQuery] = useState('');
  const [open, setOpen] = useState(false);
  const [media, setMedia] = useState<MediaRecord[] | null>(null);
  const [mediaError, setMediaError] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const navigate = useNavigate();

  const results = searchItems(query, media ?? []);
  const searching = query.trim() !== '';

  // Daftar media dimuat malas saat pencarian pertama dibuka dan disegarkan
  // tiap kali dibuka lagi, agar judul sesudah upload/hapus tidak basi.
  function loadMedia() {
    api
      .listMedia()
      .then((items) => {
        setMedia(items);
        setMediaError(false);
      })
      .catch(() => setMediaError(true));
  }

  function close() {
    setOpen(false);
    setQuery('');
  }

  function submit(e: FormEvent) {
    e.preventDefault();
    if (results[0]) {
      navigate(results[0].to);
      close();
    }
  }

  function onKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    if (e.key === 'Escape') close();
    if (e.key === 'ArrowDown' && results.length > 0) {
      e.preventDefault();
      box.current?.querySelector<HTMLAnchorElement>('.search-results a')?.focus();
    }
  }

  return (
    <header className="app-header">
      <p className="header-tagline">
        GENVORA INTELLIGENCE SYSTEM
        <span>Biru Neon Antariksa AI</span>
      </p>
      <div className="header-tools">
        <div
          className="search"
          ref={box}
          onBlur={(e) => {
            if (!box.current?.contains(e.relatedTarget as Node | null)) setOpen(false);
          }}
        >
          <form className="search-form" role="search" onSubmit={submit}>
            <Icon name="search" />
            <input
              type="search"
              aria-label="Cari video atau halaman"
              placeholder="Cari video atau halaman…"
              autoComplete="off"
              value={query}
              onFocus={() => {
                setOpen(true);
                loadMedia();
              }}
              onChange={(e) => {
                setQuery(e.target.value);
                setOpen(true);
              }}
              onKeyDown={onKeyDown}
            />
          </form>
          {open && searching && (
            <div className="search-panel">
              {results.length > 0 ? (
                <ul className="search-results">
                  {results.map((r) => (
                    <li key={r.id}>
                      <Link to={r.to} onClick={close}>
                        <Icon name={r.kind === 'video' ? 'film' : 'spark'} />
                        <span className="search-result-text">
                          <strong className="truncate">{r.label}</strong>
                          <small className="muted">{r.hint}</small>
                        </span>
                        <Icon name="arrow" className="search-result-arrow" />
                      </Link>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="muted search-empty" role="status">
                  {media === null && !mediaError ? 'Memuat daftar video…' : 'Tidak ada video atau halaman yang cocok.'}
                </p>
              )}
              {mediaError && results.length > 0 && <p className="muted search-empty">Daftar video tidak dapat dimuat; hasil halaman tetap ditampilkan.</p>}
            </div>
          )}
        </div>
        {active > 0 && (
          <span className="live-pill job-pill" role="status">
            <i aria-hidden="true" />
            {active} pekerjaan aktif
          </span>
        )}
        <span className="live-pill" data-live={live}>
          <i aria-hidden="true" />
          {live ? 'Terhubung langsung' : 'Menyambung ulang…'}
        </span>
      </div>
    </header>
  );
}
