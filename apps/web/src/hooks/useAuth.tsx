import { createContext, ReactNode, useCallback, useContext, useEffect, useMemo, useState } from 'react';
import { api, ApiError, UNAUTHORIZED_EVENT } from '../services/api';

type Status = 'loading' | 'offline' | 'login' | 'ready';

interface Ctx {
  status: Status;
  authRequired: boolean;
  login: (password: string) => Promise<void>;
  logout: () => Promise<void>;
  retry: () => void;
}

const AuthContext = createContext<Ctx | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
  const [status, setStatus] = useState<Status>('loading');
  const [authRequired, setAuthRequired] = useState(false);

  const check = useCallback(() => {
    setStatus('loading');
    api
      .me()
      .then((s) => {
        setAuthRequired(s.auth_required);
        setStatus(s.authenticated ? 'ready' : 'login');
      })
      .catch(() => setStatus('offline'));
  }, []);

  useEffect(check, [check]);

  useEffect(() => {
    const onUnauthorized = () => setStatus((cur) => (cur === 'ready' ? 'login' : cur));
    window.addEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
    return () => window.removeEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
  }, []);

  const login = useCallback(async (password: string) => {
    try {
      const s = await api.login(password);
      setAuthRequired(s.auth_required);
      setStatus('ready');
    } catch (e) {
      if (e instanceof ApiError && e.status === 401) throw new ApiError('Kata sandi salah.', 401);
      throw e;
    }
  }, []);

  const logout = useCallback(async () => {
    await api.logout().catch(() => undefined);
    setStatus('login');
  }, []);

  const value = useMemo(() => ({ status, authRequired, login, logout, retry: check }), [status, authRequired, login, logout, check]);
  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): Ctx {
  const c = useContext(AuthContext);
  if (!c) throw new Error('useAuth harus dipakai di dalam AuthProvider');
  return c;
}
