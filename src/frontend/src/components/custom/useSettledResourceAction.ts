import type { KnownResourceName, ResourceType, UseMutateVariables } from '@/api/types';
import { ownsErrorFeedback, runFollowUp, runWithProgress } from '@/lib/action-feedback';
import { useSetSelectedResources } from '@/lib/atoms';
import { useMutate } from '@/lib/hooks';
import { notifyRequestError, requestErrorStatus } from '@/lib/request-error';
import { useLocation, useNavigate } from 'react-router';
import { toast } from 'sonner';
import { useEffect, useRef, useState } from 'react';

type Item = { id: string; name?: string | null };
type SettledOptions = { title: string; rejectOnFailure?: boolean };

async function settleResources<T>(items: T[], mutate: (item: T) => Promise<unknown>) {
  const outcomes = await Promise.allSettled(items.map(async (item) => mutate(item)));
  return {
    succeeded: items.filter((_, index) => outcomes[index].status === 'fulfilled'),
    failed: outcomes.flatMap((outcome, index) =>
      outcome.status === 'rejected' ? [{ item: items[index], error: outcome.reason as unknown }] : [],
    ),
  };
}

function reportFailures(failed: { item: Item; error: unknown }[], title: string) {
  for (const { item, error } of failed) {
    if (requestErrorStatus(error) === 401) continue;
    notifyRequestError(error, { title: `${title} failed for ${item.name || '1 resource'}` });
  }
}

export function useSettledResourceAction<T extends Item>(
  items: T[],
  mutate: (item: T) => Promise<unknown>,
  completed: (succeeded: T[]) => void | Promise<unknown>,
  { title, rejectOnFailure = false }: SettledOptions,
) {
  const running = useRef(false);
  const [isPending, setPending] = useState(false);
  return {
    canExecute: items.length > 0,
    isPending,
    run: async () => {
      if (running.current || !items.length) return;
      running.current = true;
      setPending(true);
      try {
        const { succeeded, failed } = await runWithProgress({ title, resources: items }, () =>
          settleResources(items, mutate),
        );
        await runFollowUp(title, succeeded, () => completed(succeeded));
        reportFailures(failed, title);
        if (rejectOnFailure && failed.length) throw failed[0].error;
      } finally {
        running.current = false;
        setPending(false);
      }
    },
  };
}

export type RemoveOptions<T, K extends KnownResourceName> = SettledOptions & {
  type: ResourceType;
  listPath?: string;
  mutateKey: K;
  variables: (item: T) => UseMutateVariables<K>;
  onRemoved?: () => void | Promise<unknown>;
  message: (success: number, total: number) => string;
};

export function useRemoveResourceAction<T extends Item, K extends KnownResourceName>(
  items: T[],
  options: RemoveOptions<T, K>,
) {
  const { mutateAsync } = useMutate(options.mutateKey, ownsErrorFeedback);
  const setSelected = useSetSelectedResources<T>(options.type);
  const location = useLocation();
  const navigate = useNavigate();
  const path = useRef<string | null>(null);
  useEffect(() => {
    path.current = location.pathname.replace(/\/$/, '');
    return () => {
      path.current = null;
    };
  }, [location.pathname]);
  return useSettledResourceAction(
    items,
    (item) => mutateAsync(options.variables(item)),
    async (succeeded) => {
      const ids = new Set(succeeded.map((item) => item.id));
      setSelected((current) => current.filter((item) => !ids.has(item.id)));
      const { listPath } = options;
      if (listPath && succeeded.some((item) => path.current === `${listPath}/edit/${item.id}`))
        navigate(listPath, { replace: true });
      if (ids.size) {
        toast.success(options.message(ids.size, items.length));
        await options.onRemoved?.();
      }
    },
    options,
  );
}
