import { createContext, ReactNode, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import { api } from '../services/api';
import { DEFAULT_OPTIONS, effectiveOptions } from '../lib/options';
import type { EffectiveOptions, ProcessingOptions } from '../types';

interface Ctx {
  options: ProcessingOptions;
  effective: EffectiveOptions;
  loaded: boolean;
  error: string | null;
  update: (patch: Partial<ProcessingOptions>) => Promise<void>;
  reset: () => Promise<void>;
}

const OptionsContext = createContext<Ctx | null>(null);

export function OptionsProvider({ children }: { children: ReactNode }) {
  const [options, setOptions] = useState<ProcessingOptions>(DEFAULT_OPTIONS);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const current = useRef(options);
  current.current = options;

  useEffect(() => {
    api
      .getSettings()
      .then((r) => setOptions(r.options))
      .catch((e: Error) => setError(e.message))
      .finally(() => setLoaded(true));
  }, []);

  const apply = useCallback(async (next: ProcessingOptions) => {
    const prev = current.current;
    setOptions(next); // optimistis: saklar langsung bergerak
    current.current = next;
    try {
      setOptions((await api.putSettings(next)).options);
      setError(null);
    } catch (e) {
      setOptions(prev);
      current.current = prev;
      setError(`Pengaturan tidak tersimpan: ${(e as Error).message}`);
    }
  }, []);

  const update = useCallback((patch: Partial<ProcessingOptions>) => apply({ ...current.current, ...patch }), [apply]);
  const reset = useCallback(() => apply(DEFAULT_OPTIONS), [apply]);

  const value = useMemo<Ctx>(
    () => ({ options, effective: effectiveOptions(options), loaded, error, update, reset }),
    [options, loaded, error, update, reset],
  );
  return <OptionsContext.Provider value={value}>{children}</OptionsContext.Provider>;
}

export function useOptions(): Ctx {
  const c = useContext(OptionsContext);
  if (!c) throw new Error('useOptions harus dipakai di dalam OptionsProvider');
  return c;
}
