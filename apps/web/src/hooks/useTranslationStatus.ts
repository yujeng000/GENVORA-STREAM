import { useEffect, useState } from 'react';
import { api } from '../services/api';
import type { TranslationStatus } from '../types';

/** Status provider terjemahan. `refreshKey` berubah -> periksa ulang (mis. setelah job selesai). */
export function useTranslationStatus(refreshKey: string | number = 0): TranslationStatus | null {
  const [status, setStatus] = useState<TranslationStatus | null>(null);
  useEffect(() => {
    let cancelled = false;
    api
      .translationStatus()
      .then((s) => !cancelled && setStatus(s))
      .catch(() => !cancelled && setStatus({ configured: false, available: false, provider: null, providers: [], retries: 0, reason: 'Status provider tidak dapat dimuat.' }));
    return () => {
      cancelled = true;
    };
  }, [refreshKey]);
  return status;
}
