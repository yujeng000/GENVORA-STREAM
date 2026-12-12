import { useCallback, useEffect, useState } from 'react';
import { api } from '../services/api';
import type { VideoOverrides, VideoSettingsResponse } from '../types';

/**
 * Pengaturan per video: global + override + nilai efektif dari backend.
 * Dimuat ulang saat `globalKey` berubah (pengaturan global diubah) supaya video yang mengikuti global ikut berubah.
 */
export function useVideoSettings(mediaId: string, globalKey: string) {
  const [settings, setSettings] = useState<VideoSettingsResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let cancelled = false;
    api
      .getVideoSettings(mediaId)
      .then((s) => {
        if (!cancelled) {
          setSettings(s);
          setError(null);
        }
      })
      .catch((e: Error) => !cancelled && setError(e.message));
    return () => {
      cancelled = true;
    };
  }, [mediaId, globalKey]);

  const save = useCallback(
    async (next: VideoOverrides) => {
      setSaving(true);
      try {
        setSettings(await api.putVideoSettings(mediaId, next));
        setError(null);
      } catch (e) {
        setError(`Pengaturan video tidak tersimpan: ${(e as Error).message}`);
      } finally {
        setSaving(false);
      }
    },
    [mediaId],
  );

  return { settings, error, saving, save };
}
