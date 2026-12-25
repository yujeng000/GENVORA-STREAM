import { useEffect, useState } from 'react';
import { NavLink, Route, Routes, useLocation } from 'react-router-dom';
import { AppHeader } from './components/AppHeader';
import { Icon, type IconName } from './components/Icon';
import { BotanicalBackdrop, Orb } from './components/Orb';
import { useAuth } from './hooks/useAuth';
import { useJobs } from './hooks/useJobs';
import { orbState } from './lib/dashboard';
import { NotFound } from './pages/NotFound';
import { Dashboard } from './pages/Dashboard';
import { Library } from './pages/Library';
import { Providers } from './pages/Providers';
import { Queue } from './pages/Queue';
import { Settings } from './pages/Settings';
import { Subtitles } from './pages/Subtitles';
import { Streaming } from './pages/Streaming';
import { Upload } from './pages/Upload';
import { Watch } from './pages/Watch';
import { api } from './services/api';
import type { Health } from './types';

/** Rute nyata aplikasi, tepat satu tautan tiap rute di rail (kontrak E2E). */
const NAV: { to: string; label: string; icon: IconName; end?: boolean }[] = [
  { to: '/', label: 'Beranda', icon: 'home', end: true },
  { to: '/stream', label: 'Streaming online', icon: 'stream' },
  { to: '/upload', label: 'Unggah video', icon: 'upload' },
  { to: '/library', label: 'Pustaka', icon: 'library' },
  { to: '/subtitles', label: 'Subtitle', icon: 'subtitles' },
  { to: '/queue', label: 'Antrean', icon: 'queue' },
  { to: '/providers', label: 'Provider', icon: 'providers' },
  { to: '/settings', label: 'Pengaturan', icon: 'settings' },
];

export function App() {
  const { authRequired, logout } = useAuth();
  const { jobs, active, live } = useJobs();
  const orb = orbState(jobs, live, Math.floor(Date.now() / 1000));
  const { pathname } = useLocation();
  const [health, setHealth] = useState<Health | null>(null);
  const [healthError, setHealthError] = useState(false);
  // Sidebar command center dapat diperkecil (v0.14.0); pilihan hanya
  // preferensi tampilan lokal. Label menu tetap ada sebagai aria-label.
  const [collapsed, setCollapsed] = useState(() => {
    try {
      return window.localStorage.getItem('gv-rail-collapsed') === '1';
    } catch {
      return false;
    }
  });
  const toggleRail = () =>
    setCollapsed((prev) => {
      try {
        window.localStorage.setItem('gv-rail-collapsed', prev ? '0' : '1');
      } catch {
        /* penyimpanan lokal tidak tersedia: pilihan berlaku sesi ini saja */
      }
      return !prev;
    });

  // Versi dan keadaan backend di rail adalah `health` apa adanya; nomor
  // rilis tidak pernah dikarang UI.
  useEffect(() => {
    api
      .health()
      .then(setHealth)
      .catch(() => setHealthError(true));
  }, []);

  return (
    <div className="shell" data-collapsed={collapsed}>
      <BotanicalBackdrop />
      <aside className="rail">
        <NavLink to="/" className="brand" aria-label="GenVora-Stream, ke beranda">
          <Orb variant="brand" phase={orb.phase} kind={orb.job?.kind ?? null} live={live} />
          <span className="brand-text">
            <span className="brand-name">
              GenVora-<em>Stream</em>
            </span>
            <span className="brand-tagline">AI Video • Transcribe • Translate</span>
          </span>
        </NavLink>
        <nav aria-label="Menu utama">
          {NAV.map((item) => (
            <NavLink key={item.to} to={item.to} end={item.end} aria-label={item.label} title={collapsed ? item.label : undefined}>
              <Icon name={item.icon} />
              <span className="rail-label">{item.label}</span>
              {item.to === '/queue' && active > 0 && (
                <small className="badge" aria-label={`${active} pekerjaan aktif`}>
                  {active}
                </small>
              )}
            </NavLink>
          ))}
        </nav>
        <button
          type="button"
          className="rail-toggle"
          aria-expanded={!collapsed}
          aria-label={collapsed ? 'Perluas menu' : 'Perkecil menu'}
          title={collapsed ? 'Perluas menu' : 'Perkecil menu'}
          onClick={toggleRail}
        >
          <Icon name={collapsed ? 'expand' : 'collapse'} />
          <span className="rail-label">{collapsed ? 'Perluas menu' : 'Perkecil menu'}</span>
        </button>
        {/* Kartu status lokal nyata, bukan paket Pro dan bukan tautan rute kedua. */}
        <div className="rail-status">
          {/* Status sistem/pekerjaan ringkas dari data nyata (rev4). */}
          <div className="rail-system" role="status">
            <span className="rail-system-text">
              <strong>Status sistem</strong>
              <small>{orb.label}</small>
            </span>
          </div>
          <p className="rail-online" data-ok={health !== null && !healthError}>
            <i aria-hidden="true" />
            {health ? 'Online' : healthError ? 'Backend tidak terhubung' : 'Memeriksa…'}
            {health && <span className="muted">v{health.version}</span>}
          </p>
          <p className="muted">
            {active > 0 ? `${active} pekerjaan aktif` : 'Tidak ada proses aktif'} · {live ? 'koneksi langsung' : 'menyambung ulang…'}
          </p>
          {/* AGPL-3.0 bagian 13: pengguna jaringan harus bisa memperoleh kode sumber. */}
          <p className="muted">
            <a href="https://github.com/yujeng000/GENVORA-STREAM" target="_blank" rel="noreferrer">
              Kode sumber (AGPL-3.0)
            </a>
          </p>
        </div>
        {authRequired && (
          <nav aria-label="Sesi" className="rail-later">
            <button className="rail-logout" aria-label="Keluar" title={collapsed ? 'Keluar' : undefined} onClick={() => void logout()}>
              <Icon name="logout" />
              <span className="rail-label">Keluar</span>
            </button>
          </nav>
        )}
      </aside>
      <div className="content">
        <AppHeader live={live} active={active} />
        <main className={pathname === '/' ? 'main main-wide' : 'main'}>
          <Routes>
            <Route path="/" element={<Dashboard />} />
            <Route path="/stream" element={<Streaming />} />
            <Route path="/upload" element={<Upload />} />
            <Route path="/library" element={<Library />} />
            <Route path="/subtitles" element={<Subtitles />} />
            <Route path="/queue" element={<Queue />} />
            <Route path="/watch/:id" element={<Watch />} />
            <Route path="/settings" element={<Settings />} />
            <Route path="/providers" element={<Providers />} />
            <Route path="*" element={<NotFound />} />
          </Routes>
        </main>
      </div>
    </div>
  );
}
