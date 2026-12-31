import { ResourceType } from '@/api/types';
import { atom, PrimitiveAtom, useAtom, useSetAtom } from 'jotai';
import { atomFamily } from 'jotai-family';
import { TaskSpec, TaskSheetState } from '@/components/custom/task-sheet';
import { Operations } from './operations';
import { useCallback, useContext, useEffect } from 'react';
import { useSearchParams } from 'react-router';
import { ActivityEventType, ActivityResourceType, AlertResourceType, AlertType } from '@/api/generated/api.types';

const segmentTitleAtom = atom<{ action: string; name: string } | null>(null);
const taskSheetAtom = atomFamily((_: ResourceType) => atom<TaskSheetState>({ open: false }));
const selectedResourcesAtoms = atomFamily((_: string) => atom<any[]>([]));
const resourceFilterAtom = atomFamily((_: ResourceType) => atom<{ item: any } | null>(null));
const inlineSubHeaderAtom = atomFamily((_: ResourceType) => atom<boolean>(false));

export type UserQueryState = { userName: string | undefined } & { page: number; pageSize: number };
export type TeamQueryState = { teamName: string | undefined } & { page: number; pageSize: number };
export type ActivityQueryState = ActivityFiltersState & { page: number; pageSize: number };
export type AlertEventQueryState = AlertEventFiltersState & { page: number; pageSize: number };

const userQueryAtom = atom<UserQueryState>({ userName: '', page: 1, pageSize: 50 });
const teamQueryAtom = atom<TeamQueryState>({ teamName: '', page: 1, pageSize: 50 });
const activityQueryAtom = atom<ActivityQueryState>({
  resourceType: 'All',
  eventType: 'All',
  resourceId: undefined,
  page: 1,
  pageSize: 50,
});

const alertEventQueryAtom = atom<AlertEventQueryState>({
  resourceType: 'All',
  alertType: 'All',
  resourceId: undefined,
  unresolvedOnly: false,
  page: 1,
  pageSize: 50,
});

export function useActivityQuery() {
  return useAtomUrlSync<ActivityQueryState>({
    atom: activityQueryAtom,
    params: ['resourceType', 'eventType', 'resourceId', 'page', 'pageSize'],
    defaults: { resourceType: 'All', eventType: 'All', resourceId: undefined, page: 1, pageSize: 50 },
    serialize: (v, key) => {
      if (key === 'resourceId') {
        return v ? String(v) : null;
      }
      return v === 'All' ? null : String(v);
    },
    deserialize: (raw, key) => {
      if (key === 'page' || key === 'pageSize') {
        return readPagingParam(raw, key);
      }
      if (key === 'resourceId') {
        return raw ?? undefined;
      }
      return (raw ?? 'All') as any;
    },
  });
}

function readPagingParam(raw: string | null, key: keyof PagingState) {
  const n = Number(raw);
  return Number.isSafeInteger(n) && n > 0 ? n : key === 'page' ? 1 : 50;
}

const accessFilters = {
  serialize: (value: string | number | undefined) => (value ? String(value) : null),
  deserialize: (raw: string | null, key: string) =>
    key === 'page' || key === 'pageSize' ? readPagingParam(raw, key) : (raw ?? undefined),
};

export function useUserQuery() {
  return useAtomUrlSync<UserQueryState>({
    atom: userQueryAtom,
    params: ['userName', 'page', 'pageSize'],
    defaults: { userName: undefined, page: 1, pageSize: 50 },
    ...accessFilters,
  });
}

export function useTeamQuery() {
  return useAtomUrlSync<TeamQueryState>({
    atom: teamQueryAtom,
    params: ['teamName', 'page', 'pageSize'],
    defaults: { teamName: undefined, page: 1, pageSize: 50 },
    ...accessFilters,
  });
}

export function useAlertEventQuery() {
  return useAtomUrlSync<AlertEventQueryState>({
    atom: alertEventQueryAtom,
    params: ['resourceType', 'alertType', 'resourceId', 'unresolvedOnly', 'page', 'pageSize'],
    defaults: {
      resourceType: 'All',
      alertType: 'All',
      resourceId: undefined,
      unresolvedOnly: false,
      page: 1,
      pageSize: 50,
    },
    serialize: (v, key) => {
      if (key === 'unresolvedOnly') {
        return v === true ? 'true' : null;
      }
      if (key === 'resourceId') {
        return v ? String(v) : null;
      }
      return v === 'All' ? null : String(v);
    },
    deserialize: (raw, key) => {
      if (key === 'page' || key === 'pageSize') {
        return readPagingParam(raw, key);
      }
      if (key === 'unresolvedOnly') {
        return raw === 'true';
      }
      if (key === 'resourceId') {
        return raw ?? undefined;
      }
      return (raw ?? 'All') as any;
    },
  });
}

export type PagingState = {
  page: number;
  pageSize: number;
};

export type ActivityFiltersState = {
  resourceType: ActivityResourceType | 'All';
  eventType: ActivityEventType | 'BackupRunFailed' | 'All';
  resourceId: string | undefined;
};

export type AlertEventFiltersState = {
  alertType: AlertType | 'All';
  resourceId: string | undefined;
  unresolvedOnly: boolean | undefined;
  resourceType: AlertResourceType | 'All';
};

export function useSegmentTitle() {
  const [segmentTitle, setSegmentTitle] = useAtom(segmentTitleAtom);
  return [segmentTitle, setSegmentTitle] as const;
}

export function useSetSelectedResources<T>(key: ResourceType) {
  return useSetAtom(selectedResourcesAtoms(key)) as (items: T[] | ((current: T[]) => T[])) => void;
}

export function useSelectedResources<T>(key: ResourceType) {
  const [selected, setSelected] = useAtom(selectedResourcesAtoms(key));
  return [selected as T[], setSelected as (items: T[] | ((current: T[]) => T[])) => void] as const;
}

export function useResourceFilter<T extends object = any>(key: ResourceType) {
  const [filter, setFilter] = useAtom(resourceFilterAtom(key));
  return [filter as T | null, setFilter as (value: T | null) => void] as const;
}

export function useTaskSheet(type: ResourceType) {
  const [state, setState] = useAtom(taskSheetAtom(type));

  const operations = useContext(Operations);
  const open = useCallback(
    (task: TaskSpec) => {
      if (
        operations &&
        !['activity', 'alertEvent', 'backupRunLogs', 'backupRestoreRunLogs', 'build'].includes(task.kind)
      ) {
        operations.start(type, task);
        return;
      }
      setState({ open: true, task });
    },
    [setState, type, operations],
  );
  const close = useCallback(() => setState((s) => ({ ...s, open: false })), [setState]);

  return { state, open, close } as const;
}

export function useInlineSubHeader(type: ResourceType) {
  const [open, setOpen] = useAtom(inlineSubHeaderAtom(type));
  const show = () => setOpen(true);
  const hide = () => setOpen(false);
  const toggle = () => setOpen((v) => !v);
  return { open, show, hide, toggle } as const;
}

type UrlSyncConfig<T> = {
  atom: PrimitiveAtom<T>;
  params: (keyof T)[];
  serialize: (value: T[keyof T], key: keyof T) => string | null;
  deserialize: (raw: string | null, key: keyof T) => T[keyof T];
  defaults: T;
};

function useAtomUrlSync<T extends Record<string, any>>(config: UrlSyncConfig<T>) {
  const { atom, params, serialize, deserialize, defaults } = config;
  const [state, setState] = useAtom(atom);
  const [searchParams, setSearchParams] = useSearchParams();

  useEffect(() => {
    setState((prev) => {
      const next: Partial<T> = {};
      let hasChanged = false;

      for (const key of params) {
        const raw = searchParams.get(String(key));
        const value = deserialize(raw, key);
        if (value !== prev[key]) {
          next[key] = value as any;
          hasChanged = true;
        }
      }

      return hasChanged ? { ...prev, ...next } : prev;
    });
  }, [searchParams, setState, params, deserialize]);

  const setSyncedState = useCallback(
    (patch: Partial<T>) => {
      setState((prev) => {
        const next = { ...prev, ...patch };

        const nextParams = new URLSearchParams(searchParams);
        params.forEach((key) => {
          const serialized = serialize(next[key], key);
          if (serialized === null || next[key] === defaults[key]) {
            nextParams.delete(String(key));
          } else {
            nextParams.set(String(key), serialized);
          }
        });

        if (nextParams.toString() !== searchParams.toString()) {
          setSearchParams(nextParams, { replace: true });
        }

        return next;
      });
    },
    [searchParams, setSearchParams, setState, params, serialize, defaults],
  );

  return [state, setSyncedState] as const;
}
