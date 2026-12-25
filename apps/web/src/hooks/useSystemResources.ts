import { useEffect, useState } from 'react';
import { api } from '../services/api';
import type { SystemResources } from '../types';

/**
 * Polling monitoring resource hanya saat halaman relevan dan tab terlihat
 * (v0.14.0). Tab tersembunyi menghentikan timer; kembali terlihat langsung
 * mengambil sampel baru. Galat tidak mengarang data: sampel terakhir tetap
 * tampil dengan penanda galat, atau null bila belum pernah berhasil.
 */
export function useSystemResources(enabled = true, intervalMs = 3000) {
  const [resources, setResources] = useState<SystemResources | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!enabled) return;
    let cancelled = false;
    let timer: number | undefined;

    const load = () => {
      if (document.visibilityState !== 'visible') return;
      api
        .systemResources()
        .then((r) => {
          if (cancelled) return;
          setResources(r);
          setError(null);
        })
        .catch((e: Error) => {
          if (!cancelled) setError(e.message);
        });
    };
    const start = () => {
      load();
      window.clearInterval(timer);
      timer = window.setInterval(load, intervalMs);
    };
    const onVisibility = () => {
      if (document.visibilityState === 'visible') start();
      else window.clearInterval(timer);
    };
    start();
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [enabled, intervalMs]);

  return { resources, error };
}
