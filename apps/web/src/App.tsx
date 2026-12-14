import { NavLink, Route, Routes } from 'react-router-dom';
import { useAuth } from './hooks/useAuth';
import { useJobs } from './hooks/useJobs';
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

export function App() {
  const { authRequired, logout } = useAuth();
  const { active } = useJobs();
  return (
    <div className="shell">
      <aside className="rail">
        <NavLink to="/" className="brand" aria-label="GenVora-Stream, ke beranda">
          GenVora<span>Stream</span>
        </NavLink>
        <nav aria-label="Menu utama">
          <NavLink to="/" end>Beranda</NavLink>
          <NavLink to="/stream">Streaming online</NavLink>
          <NavLink to="/upload">Unggah video</NavLink>
          <NavLink to="/library">Pustaka</NavLink>
          <NavLink to="/subtitles">Subtitle</NavLink>
          <NavLink to="/queue">
            Antrean
            {active > 0 && <small className="badge" aria-label={`${active} pekerjaan aktif`}>{active}</small>}
          </NavLink>
          <NavLink to="/providers">Provider</NavLink>
          <NavLink to="/settings">Pengaturan</NavLink>
        </nav>
        {authRequired && (
          <nav aria-label="Sesi" className="rail-later">
            <button className="rail-logout" onClick={() => void logout()}>
              Keluar
            </button>
          </nav>
        )}
      </aside>
      <main className="main">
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
  );
}
