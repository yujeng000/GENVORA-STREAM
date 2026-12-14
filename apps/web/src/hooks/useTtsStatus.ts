import { useEffect, useState } from 'react';
import { api } from '../services/api';
import type { TtsStatus } from '../types';

/** Status provider TTS. `refreshKey` berubah -> periksa ulang (mis. setelah job dubbing selesai). */
export function useTtsStatus(refreshKey: string | number = 0): TtsStatus | null {
  const [status, setStatus] = useState<TtsStatus | null>(null);
  useEffect(() => {
    let cancelled = false;
    api
      .ttsStatus()
      .then((s) => !cancelled && setStatus(s))
      .catch(() => !cancelled && setStatus({ configured: false, available: false, provider: null, providers: [], default_voice: null, retries: 0, reason: 'Status provider TTS tidak dapat dimuat.' }));
    return () => {
      cancelled = true;
    };
  }, [refreshKey]);
  return status;
}
