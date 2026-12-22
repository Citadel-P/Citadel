import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { jwtDecode } from 'jwt-decode';
import { toast } from 'sonner';
import { UserTheme } from '@/api/generated/api.types';
import { useApiClientContext } from '@/api/api-client-context';
import { useAuthContext } from '@/features/auth/auth-context';
import { useSaveConfirmation } from '@/hooks/useSaveConfirmation';
import { useRead } from '@/lib/hooks';
import { AppearanceContext, PreferencesUserContext, type AppearanceField } from './appearance-context';
import { DEFAULT_APPEARANCE, appearanceFromProfile, appearancePatch } from './appearance-config';
import { applyAppearanceToDocument, SYSTEM_MODE_QUERY } from './apply-appearance';
import { readAppearance, readBootstrapAppearance, setAppearanceUser, writeAppearance } from './appearance-storage';
import type { AppearancePreferences } from './appearance-types';

type Session = {
  userId?: string;
  pending: Partial<AppearancePreferences>;
  lastEdit?: AppearanceField;
  saving: boolean;
  edited: boolean;
  controller: AbortController;
};
export function AppearanceProvider({ children }: { children: ReactNode }) {
  const { apiClient } = useApiClientContext();
  const { accessToken, isAuthenticated, isAuthReady } = useAuthContext();
  const queryClient = useQueryClient();
  const userId = useMemo(() => {
    if (!isAuthenticated || !accessToken) return undefined;
    try {
      return jwtDecode<{ sub: string }>(accessToken).sub;
    } catch {
      return undefined;
    }
  }, [accessToken, isAuthenticated]);
  const [savedField, setSaved] = useSaveConfirmation<AppearanceField>();
  const [preferences, setPreferences] = useState(readBootstrapAppearance);
  const current = useRef(preferences);
  const session = useRef<Session>({
    userId,
    pending: {},
    saving: false,
    edited: false,
    controller: new AbortController(),
  });
  const [systemDark, setSystemDark] = useState(() => window.matchMedia(SYSTEM_MODE_QUERY).matches);
  const query = useRead('getProfilePreferences', undefined, { enabled: !!userId, cacheRevision: userId });
  const apply = useCallback((value: AppearancePreferences, id?: string) => {
    current.current = value;
    setPreferences(value);
    writeAppearance(value, id);
  }, []);
  useLayoutEffect(() => {
    if (!isAuthReady) return;
    session.current.controller.abort();
    session.current = { userId, pending: {}, saving: false, edited: false, controller: new AbortController() };
    setSaved(false);
    setAppearanceUser(userId);
    // Account changes must replace the cached appearance before the next paint.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    apply(readAppearance(userId), userId);
    return () => session.current.controller.abort();
  }, [userId, isAuthReady, apply, setSaved]);
  useEffect(() => {
    if (query.data && userId && !session.current.edited) apply(appearanceFromProfile(query.data.data), userId);
  }, [query.data, userId, apply]);
  useEffect(() => {
    const media = window.matchMedia(SYSTEM_MODE_QUERY);
    const update = () => setSystemDark(media.matches);
    update();
    media.addEventListener('change', update);
    return () => media.removeEventListener('change', update);
  }, []);
  useLayoutEffect(() => {
    applyAppearanceToDocument(preferences, systemDark);
  }, [preferences, systemDark]);

  const update = useCallback(
    (field: AppearanceField, patch: Partial<AppearancePreferences>) => {
      const active = session.current;
      const changed = Object.entries(patch).some(
        ([key, value]) => current.current[key as keyof AppearancePreferences] !== value,
      );
      if (!changed) return;
      setSaved(false);
      apply({ ...current.current, ...patch }, active.userId);
      active.edited = true;
      if (!active.userId) return;
      active.lastEdit = field;
      Object.assign(active.pending, patch);
      if (active.saving) return;
      active.saving = true;
      void (async () => {
        try {
          while (session.current === active && Object.keys(active.pending).length) {
            const next = active.pending;
            active.pending = {};
            try {
              const response = await apiClient.api.patchProfilePreferences(appearancePatch(next), {
                signal: active.controller.signal,
              });
              if (session.current !== active) return;
              // Preserve newer selections while acknowledging fields saved by this request.
              const value = { ...appearanceFromProfile(response.data), ...active.pending };
              apply(value, active.userId);
            } catch {
              if (session.current !== active || active.controller.signal.aborted) return;
              toast.error('Could not save appearance preference. Your selection is still active in this browser.');
              // Keep failed values for a retry when the next selection is made.
              active.pending = { ...next, ...active.pending };
              return;
            }
          }
          if (session.current === active) {
            active.edited = false;
            setSaved(active.lastEdit ?? field);
            // A read started before the patch cannot acknowledge the saved preferences.
            void queryClient.cancelQueries({ queryKey: ['getProfilePreferences'] });
            void queryClient.invalidateQueries({ queryKey: ['getProfilePreferences'] });
          }
        } finally {
          active.saving = false;
        }
      })();
    },
    [apiClient, apply, queryClient, setSaved],
  );
  const value = useMemo(
    () => ({
      preferences,
      savedField,
      effectiveMode: (preferences.mode === UserTheme.Dark || (preferences.mode === UserTheme.System && systemDark)
        ? 'dark'
        : 'light') as 'light' | 'dark',
      setMode: (mode: AppearancePreferences['mode']) => update('mode', { mode }),
      setColor: (color: AppearancePreferences['color']) => update('color', { color }),
      setFont: (font: AppearancePreferences['font']) => update('font', { font }),
      setRadius: (radius: AppearancePreferences['radius']) => update('radius', { radius }),
      setContentLayout: (contentLayout: AppearancePreferences['contentLayout']) =>
        update('contentLayout', { contentLayout }),
      setDensity: (density: AppearancePreferences['density']) => update('density', { density }),
      resetAppearance: () => update('reset', DEFAULT_APPEARANCE),
    }),
    [preferences, savedField, systemDark, update],
  );
  return (
    <PreferencesUserContext.Provider value={userId}>
      <AppearanceContext.Provider value={value}>{children}</AppearanceContext.Provider>
    </PreferencesUserContext.Provider>
  );
}
