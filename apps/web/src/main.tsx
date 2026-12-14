import '@fontsource-variable/bricolage-grotesque';
import '@fontsource-variable/instrument-sans';
import React, { ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { BrowserRouter } from 'react-router-dom';
import { App } from './App';
import { BotanicalBackdrop, Orb } from './components/Orb';
import { AuthProvider, useAuth } from './hooks/useAuth';
import { JobsProvider } from './hooks/useJobs';
import { OptionsProvider } from './hooks/useOptions';
import { Login } from './pages/Login';
import './styles/global.css';

/** Menahan seluruh aplikasi sampai status autentikasi jelas; provider data hanya aktif setelah masuk. */
function Gate({ children }: { children: ReactNode }) {
  const { status, retry } = useAuth();
  if (status === 'loading')
    return (
      <div className="splash">
        <BotanicalBackdrop />
        <Orb variant="small" />
        <p className="muted">Memuat…</p>
      </div>
    );
  if (status === 'offline')
    return (
      <div className="splash">
        <BotanicalBackdrop />
        <Orb variant="small" live={false} />
        <p className="alert" role="alert">
          Backend tidak dapat dihubungi. Pastikan <code>genvora-core</code> sedang berjalan.
        </p>
        <button className="btn" onClick={retry}>
          Coba lagi
        </button>
      </div>
    );
  if (status === 'login') return <Login />;
  return <>{children}</>;
}

createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <BrowserRouter>
      <AuthProvider>
        <Gate>
          <OptionsProvider>
            <JobsProvider>
              <App />
            </JobsProvider>
          </OptionsProvider>
        </Gate>
      </AuthProvider>
    </BrowserRouter>
  </React.StrictMode>,
);
