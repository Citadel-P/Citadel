import { useCallback, useEffectEvent, useLayoutEffect, useState } from 'react';
import { requestErrorMessage } from '@/lib/request-error';
import { useSopsAvailability } from '@/features/instance/tools';

export type ReviewResult<T> = { data: T; error?: never } | { error: string; data?: never };

// Only retain the review data locally. Neither mutation variables nor private
// review responses belong in React Query's cache.
export async function reviewSops<T>(request: Promise<{ data: T }>): Promise<ReviewResult<T>> {
  try {
    const { data } = await request;
    return { data };
  } catch (error) {
    return { error: requestErrorMessage(error) };
  }
}

// Stacks review a source selection first. Deployments and Swarm Services use one saved file.
export function useSopsTest<T>({
  enabled,
  credential,
  onTestStart,
  eligible = true,
  inspect,
  generation = 0,
  ready = true,
  newFiles = false,
  approval,
  materialRevision,
}: {
  enabled: boolean;
  credential?: string;
  onTestStart?: () => void;
  eligible?: boolean;
  inspect: (signal: AbortSignal, credentialId: string) => Promise<{ data: T }>;
  generation?: number;
  ready?: boolean;
  newFiles?: boolean;
  approval?: string | null;
  materialRevision?: number | null;
}) {
  const availability = useSopsAvailability(enabled);
  const tool = availability.isError ? undefined : availability.data?.data;
  const [material, setMaterial] = useState<number>();
  const [test, setTest] = useState<{ key: string; result?: ReviewResult<T> }>();
  // Keep the result local until Save. Never copy approval or discovered names
  // into a FormBuilder draft or let a stale request authorize a different key.
  const testKey = JSON.stringify([
    generation,
    credential,
    tool?.revision,
    tool?.ready,
    material,
    approval,
    materialRevision,
  ]);
  if (test && test.key !== testKey) setTest(undefined);
  const tested = test?.key === testKey ? test.result : undefined;
  const verified = tested?.data;
  const testing = test?.key === testKey && !tested;
  const [selection, setSelection] = useState<{ generation: number; credential: string; tool?: string | null }>();
  const revisionChanged = useCallback((revision?: number) => {
    setMaterial(revision);
    if (!revision) setSelection(undefined);
  }, []);
  const available = enabled && eligible && !!credential && !!tool?.ready;
  const pending =
    available &&
    selection?.generation === generation &&
    selection.credential === credential &&
    selection.tool === tool?.revision;
  if (selection && !pending) setSelection(undefined);
  const canTest = available && !!material && ready;
  const check = () => setTest({ key: testKey });
  // Only selection and explicit Test actions can start verification. Keep the
  // same request alive from the queued selection through its running state.
  const requested = canTest && (pending || !!onTestStart || testing);
  const verify = useEffectEvent(async (signal: AbortSignal) => {
    if (!credential) return;
    onTestStart?.();
    setSelection(undefined);
    if (!testing) check();
    const result = await reviewSops(inspect(signal, credential));
    if (!signal.aborted) setTest({ key: testKey, result });
  });
  useLayoutEffect(() => {
    if (!requested) return;
    const controller = new AbortController();
    // Allow a superseding render or unmount to cancel before using the credential.
    queueMicrotask(() => {
      if (!controller.signal.aborted) void verify(controller.signal);
    });
    return () => controller.abort();
  }, [requested, testKey]);
  function select(id: string) {
    if (!newFiles && credential === id) {
      if (canTest) check();
      return false;
    }
    setMaterial(undefined);
    // Including newly detected files advances the source generation once.
    setSelection({ generation: newFiles ? generation + 1 : generation, credential: id, tool: tool?.revision });
    return true;
  }
  return {
    tool,
    loading: availability.isLoading,
    material,
    revisionChanged,
    credential,
    pending,
    canTest,
    testing,
    error: tested?.error,
    verified,
    select,
    check,
  };
}
