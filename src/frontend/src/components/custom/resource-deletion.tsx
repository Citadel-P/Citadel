import { useMutationState } from '@tanstack/react-query';
import { Activity, createContext, useContext, useId, type ReactNode } from 'react';
import Loader from '@/components/ui/loader';
import { Navigate } from 'react-router';
import { ResourceDeletionScope, ResourceReadsPaused } from '@/lib/context/resource-deletion';

const DetailScope = createContext<string | undefined>(undefined);

// A scope belongs to one mounted detail. It works for both bulk and single
// endpoints, even when a Docker route and its delete request use different IDs.
export function ResourceDeletionBoundary({ children, returnTo }: { children: ReactNode; returnTo?: string }) {
  const scope = useId();
  const removals = useMutationState({
    filters: { predicate: (mutation) => mutation.meta?.removalScope === scope },
    select: (mutation) => mutation.state.status,
  });
  const removed = removals.includes('success');
  if (removed && returnTo) return <Navigate to={returnTo} replace />;
  return (
    <DetailScope.Provider value={scope}>
      <ResourceReadsPaused.Provider value={removed || removals.includes('pending')}>
        {children}
      </ResourceReadsPaused.Provider>
    </DetailScope.Provider>
  );
}

export function ResourceRemovalActions({ children }: { children: ReactNode }) {
  const scope = useContext(DetailScope);
  return <ResourceDeletionScope.Provider value={scope}>{children}</ResourceDeletionScope.Provider>;
}

// Keep the confirmation mounted, but disconnect streams and manual refreshes.
// React preserves drafts and tab selection if the server rejects the deletion.
export function ResourceDetailContent({ children }: { children: ReactNode }) {
  const paused = useContext(ResourceReadsPaused);
  return (
    <>
      {paused && <Loader label="Deleting…" />}
      <Activity mode={paused ? 'hidden' : 'visible'}>{children}</Activity>
    </>
  );
}
