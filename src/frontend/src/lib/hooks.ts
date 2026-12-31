import { OperationScope } from './operations';
import { ownsErrorFeedback, runWithProgress } from '@/lib/action-feedback';
import { notifyRequestError, requestErrorStatus, responseError } from '@/lib/request-error';
import { resources } from '@/api/generated/resources';
import { invokeResource, resourceQueryKey } from '@/api/dispatch';
import { resourceReadOptions } from '@/api/read-options';
import {
  useMutation,
  UseMutationOptions,
  UseMutationResult,
  useQuery,
  useQueryClient,
  UseQueryOptions,
  UseQueryResult,
} from '@tanstack/react-query';
import { useApiClientContext } from '@/api/api-client-context';
import { SaveNoticeContext } from './context/save-notice';
import { ResourceDeletionScope, ResourceReadsPaused } from './context/resource-deletion';
import { ReadAdmissionContext } from './read-admission';
import { useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import {
  Cancellable,
  KnownResourceName,
  PluralResourceMap,
  ResourceResponse,
  ResourceType,
  ReversePluralResourceMap,
  UseMutateVariables,
  UseReadArgs,
} from '@/api/types';
import { useGetValidationErrors } from '@/hooks/useGetValidationErrors';
import { toast } from 'sonner';
import { useParams, useNavigate } from 'react-router';
import {
  ApplyDeploymentInput,
  ApplyStackInput,
  HostImportRequest,
  ServerBackupsHttpQueueInput,
  RunInput,
  PullImageInput,
  RestoreInput,
  RollbackStackInput,
  ScaleSwarmServiceInput,
} from '@/api/generated/api.types';
import { useAuthContext } from '@/features/auth/auth-context';

export function useRead<
  TResource extends KnownResourceName,
  TResult extends ResourceResponse<TResource> = ResourceResponse<TResource>,
>(
  resource: TResource,
  args?: NoInfer<UseReadArgs<TResource>>,
  options?: Omit<
    UseQueryOptions<TResult, Error, TResult, ReturnType<typeof resourceQueryKey<TResource>>>,
    'queryKey' | 'queryFn'
  > & { cacheRevision?: string },
): UseQueryResult<TResult, Error> {
  const { apiClient } = useApiClientContext();
  const admit = useContext(ReadAdmissionContext);
  const paused = useContext(ResourceReadsPaused);
  const query = resourceReadOptions(apiClient, resource, args);
  // A new revision must not reuse a previous response. Keep it out of the HTTP arguments.
  const { cacheRevision, ...readOptions } = options ?? {};
  return useQuery<TResult, Error, TResult, ReturnType<typeof resourceQueryKey<TResource>>>({
    queryKey: cacheRevision ? [resource, { ...query.queryKey[1], cacheRevision }] : query.queryKey,
    queryFn: (context) => {
      const read = () => query.queryFn!(context) as Promise<TResult>;
      return admit ? admit(context.signal, read) : read();
    },
    ...readOptions,
    subscribed: !paused && readOptions.subscribed !== false,
    enabled: query.enabled ? (options?.enabled ?? true) : false,
  });
}

export function useMutate<TResource extends KnownResourceName>(
  resource: TResource,
  options?: Omit<UseMutationOptions<ResourceResponse<TResource>, Error, UseMutateVariables<TResource>>, 'mutationFn'>,
) {
  const { apiClient } = useApiClientContext();
  const removalScope = useContext(ResourceDeletionScope);
  const resDef = resources[resource];
  if (!resDef) throw new Error(`Unknown resource: ${String(resource)}`);

  const removesResource =
    resource === 'detachStack' ||
    (resDef.method === 'DELETE' && (resource.startsWith('delete') || resource.startsWith('archive')));
  const mutation = useMutation<ResourceResponse<TResource>, Error, UseMutateVariables<TResource>>({
    mutationKey: [resource],
    ...options,
    meta: removalScope && removesResource ? { ...options?.meta, removalScope } : options?.meta,
    mutationFn: (variables) => invokeResource<TResource>(apiClient, resource, variables),
  });

  const validationErrors = useGetValidationErrors(mutation.error);

  return {
    ...mutation,
    // React Query retains mutation variables. Private inputs must stay in the
    // form and the request, including when a failed save can be retried.
    async savePrivate(variables: UseMutateVariables<TResource>) {
      try {
        return await invokeResource<TResource>(apiClient, resource, variables);
      } catch (error) {
        if (!options?.meta?.suppressErrorToast) notifyRequestError(error);
        throw error;
      }
    },
    validationErrors,
  } as UseMutationResult<ResourceResponse<TResource>, Error, UseMutateVariables<TResource>, unknown> & {
    validationErrors: ReturnType<typeof useGetValidationErrors>;
    savePrivate: (variables: UseMutateVariables<TResource>) => Promise<ResourceResponse<TResource>>;
  };
}

type ActionMutationContext = { title: string; resources: unknown; successMessage?: string };

export function useActionMutation<K extends KnownResourceName>(
  key: K,
  context: ActionMutationContext,
  options?: Omit<NonNullable<Parameters<typeof useMutate<K>>[1]>, 'meta'>,
) {
  const { mutateAsync, isPending } = useMutate(key, { ...options, ...ownsErrorFeedback });
  return {
    isPending,
    mutateAsync: (variables: UseMutateVariables<K>) =>
      runWithProgress({ ...context, operation: key }, () => mutateAsync(variables)),
  };
}

export function useDocumentTitle(...parts: string[]) {
  const title = [...parts, 'Citadel'].join(' · ');
  useEffect(() => {
    document.title = title;
  }, [title]);
}

export const useResourceParamType = (): { type: ResourceType; tab?: ResourceType } => {
  const { type, tab } = useParams();

  if (type === 'scripts') return { type: 'Script' };

  const matchPlural = (value?: string) =>
    value ? Object.values(PluralResourceMap).find((plural) => plural.toLowerCase() === value.toLowerCase()) : undefined;

  if (tab) {
    const tabPlural = matchPlural(tab);
    const typePlural = matchPlural(type);
    if (tabPlural && typePlural) {
      return {
        type: ReversePluralResourceMap[typePlural] as ResourceType,
        tab: ReversePluralResourceMap[tabPlural] as ResourceType,
      };
    }
  }

  if (type === 'platforms' || type === undefined) return { type: 'Platform' };
  if (type === 'credentials') return { type: 'Credential' };
  if (type === 'registries') return { type: 'Registry' };
  if (type === 'activities') return { type: 'Activity' };
  if (type === 'alert-rules') return { type: 'AlertRule' };
  if (type === 'git-repos') return { type: 'GitRepository' };
  if (type === 'oidc-providers') return { type: 'OidcProvider' };
  if (type === 'backup-repositories') return { type: 'BackupRepository' };
  if (type === 'backup-policies') return { type: 'BackupPolicy' };
  if (type === 'build-pools') return { type: 'BuildAgentPool' };
  if (type === 'swarm-services') return { type: 'SwarmService' };
  if (type === 'access') return { type: 'Access' };

  const typePlural = matchPlural(type);
  if (typePlural) {
    return { type: ReversePluralResourceMap[typePlural] as ResourceType };
  }

  return { type: type as ResourceType };
};

export { useLocalStorage } from '@/hooks/useLocalStorage';

export function useConfirmByName(args: {
  name: string;
  disabled?: boolean;
  onConfirm?: () => void | Promise<unknown>;
  onClose?: () => void;
  open: boolean;
}) {
  const { name, disabled, onConfirm, onClose } = args;
  const [input, setInput] = useState('');
  const [isLoading, setIsLoading] = useState(false);

  // Dialog content remains mounted during the exit animation.
  const isConfirmDisabled = !args.open || !!disabled || name !== input || isLoading;
  const handleConfirm = useCallback(() => {
    if (isConfirmDisabled) return;
    try {
      setIsLoading(true);
      const maybe = onConfirm?.();
      Promise.resolve(maybe)
        .then(() => onClose?.())
        .catch(notifyRequestError)
        .finally(() => setIsLoading(false));
    } catch (error) {
      notifyRequestError(error);
      setIsLoading(false);
    }
  }, [isConfirmDisabled, onConfirm, onClose]);

  const reset = () => setInput('');

  return { input, setInput, isLoading, isConfirmDisabled, handleConfirm, reset } as const;
}

export function useHTTPErrorHandler() {
  const client = useQueryClient();

  useEffect(() => {
    const handleError = (error: unknown) => {
      if (requestErrorStatus(error) === 401) return; // Authentication owns session recovery.
      notifyRequestError(error);
    };
    const mutationUnsubscribe = client.getMutationCache().subscribe((event) => {
      if (event.type === 'updated' && event.action.type === 'error') {
        if ((event.mutation.meta as { suppressErrorToast?: boolean } | undefined)?.suppressErrorToast) return;
        handleError(event.action.error);
      }
    });

    const queryUnsubscribe = client.getQueryCache().subscribe((event) => {
      if (event.type === 'updated' && event.action.type === 'error') {
        if ((event.query.meta as { suppressErrorToast?: boolean } | undefined)?.suppressErrorToast) return;
        handleError(event.action.error);
      }
    });

    return () => {
      mutationUnsubscribe();
      queryUnsubscribe();
    };
  }, [client]);
}
interface DialogHotkeysOptions {
  enabled?: boolean;
  confirmDisabled?: boolean;
  onConfirm?: () => void;
  onCancel?: () => void;
  confirmButtonRef?: React.RefObject<HTMLButtonElement | null>;
}

export function useDialogHotkeys({
  enabled = true,
  confirmButtonRef,
  onConfirm,
  onCancel,
  confirmDisabled = false,
}: DialogHotkeysOptions) {
  useEffect(() => {
    if (!enabled) return;

    const handler = (e: KeyboardEvent) => {
      if (e.key === 'Enter') {
        if (!confirmDisabled) {
          e.preventDefault();
          if (confirmButtonRef?.current) {
            confirmButtonRef.current.click();
          } else {
            onConfirm?.();
          }
        }
      }

      if (e.key === 'Escape') {
        e.preventDefault();
        onCancel?.();
      }
    };

    document.addEventListener('keydown', handler);
    return () => document.removeEventListener('keydown', handler);
  }, [enabled, confirmDisabled, onConfirm, onCancel, confirmButtonRef]);
}

export function useMeasuredWidth(max = 400) {
  const ref = useRef<HTMLElement | null>(null);
  const [width, setWidth] = useState<number | undefined>(undefined);

  const measure = useCallback(() => {
    const w = ref.current?.getBoundingClientRect().width;
    setWidth(w ? Math.min(w, max) : undefined);
  }, [max]);

  useLayoutEffect(() => {
    measure();
  }, [measure]);

  useEffect(() => {
    const onResize = () => measure();
    window.addEventListener('resize', onResize);
    return () => window.removeEventListener('resize', onResize);
  }, [measure]);

  return { ref, width, measure };
}

export type Dimensions = { width: number; height: number };
export const useWindowDimensions = () => {
  const [dimensions, setDimensions] = useState<Dimensions>({
    width: 0,
    height: 0,
  });
  useEffect(() => {
    const callback = () => {
      setDimensions({
        width: window.innerWidth,
        height: window.innerHeight,
      });
    };
    callback();
    window.addEventListener('resize', callback);
    return () => {
      window.removeEventListener('resize', callback);
    };
  }, []);
  return dimensions;
};

type PulledStreamProps =
  | PullImageInput
  | RestoreInput
  | ApplyDeploymentInput
  | ApplyStackInput
  | HostImportRequest
  | RollbackStackInput
  | ServerBackupsHttpQueueInput
  | RunInput
  | ScaleSwarmServiceInput
  | Record<string, never>;

const usePulledStream = (
  onChunkReceived: (chunk: string) => boolean | void,
  endpoint: string,
  onMutate?: () => void,
  method: 'POST' | 'DELETE' = 'POST',
  suppressErrorToast = false,
  identityRef?: React.RefObject<string | undefined>,
) => {
  const { apiClient } = useApiClientContext();
  const { accessToken } = useAuthContext();
  const report = useContext(OperationScope)?.report;

  const mutationFn = async (param: PulledStreamProps & Cancellable) => {
    const { signal, ...body } = param;
    const normalizedBaseUrl = (apiClient?.baseUrl ?? '').replace(/\/+$/, '');
    const normalizedEndpoint = endpoint.startsWith('/') ? endpoint : `/${endpoint}`;
    const requestUrl = `${normalizedBaseUrl}${normalizedEndpoint}`;

    const response = await fetch(requestUrl, {
      method,
      credentials: 'include',
      signal,
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${accessToken}`,
      },
      body: JSON.stringify(body),
    });

    if (!response.ok) throw await responseError(response);

    const operationId = response.headers?.get?.('x-citadel-operation-id');
    if (operationId && report && identityRef) {
      identityRef.current = operationId;
      report({ id: operationId });
    }
    const reader = response.body?.getReader();
    if (!reader) {
      throw new Error('ReadableStream is not supported or response body is null');
    }

    const decoder = new TextDecoder('utf-8');
    let done = false;
    let stoppedEarly = false;

    try {
      while (!done) {
        const { value, done: readerDone } = await reader.read();
        done = readerDone;

        if (value) {
          const chunk = decoder.decode(value, { stream: true });
          if (onChunkReceived(chunk)) {
            await reader.cancel();
            stoppedEarly = true;
            done = true;
          }
        }
      }

      if (!stoppedEarly) {
        const finalChunk = decoder.decode();
        if (finalChunk) {
          onChunkReceived(finalChunk);
        }
      }
    } catch (error) {
      console.error('Error while reading stream:', error);
      throw error;
    } finally {
      reader.releaseLock();
    }
  };

  const { mutate, mutateAsync, isPending, isSuccess, error } = useMutation({
    mutationFn,
    ...(report && { gcTime: 0, retry: false, networkMode: 'always' as const }),
    onMutate,
    meta: { suppressErrorToast },
  });

  const validationErrors = useGetValidationErrors(error);

  return { mutate, mutateAsync, isPending, isSuccess, error, validationErrors };
};

type StreamStatus = 'pending' | 'success' | 'warning' | 'error';
type StreamLogSeverity = 'info' | 'success' | 'warning' | 'error';
type StreamLogEntry = {
  message: string;
  composeKey?: string;
  policyFinding?: boolean;
  severity?: StreamLogSeverity;
};

const MAX_STREAM_HISTORY_ENTRIES = 2000;

function appendStreamMessages(previous: string[], incoming: string[]) {
  return [...new Set([...previous, ...incoming])].slice(0, MAX_STREAM_HISTORY_ENTRIES);
}
const MAX_STREAM_BUFFERED_CHARACTERS = 1024 * 1024;

export type PullLayer = {
  id: string;
  status: string;
  progress?: { current?: number; total?: number; units?: string };
};

const pullLayerStatus =
  /^(?:Pulling fs layer|Waiting|Downloading|Verifying Checksum|Download complete|Extracting|Pull complete|Already exists)$/i;

export interface StreamProgressState {
  stage?: string;
  reportedFailure: boolean;
  operationStatus: 'Running' | 'Succeeded' | 'Failed' | 'Cancelled' | 'Unconfirmed';
  layers?: PullLayer[];
  completionMessage?: string;
  logs: StreamLogEntry[];
  policyFindings: string[];
  warnings: string[];
  isPending: boolean;
  isSuccess: boolean;
  status: StreamStatus;
  error?: string;
  elapsedMs: number;
}

interface UseStreamProgressOptions<TRequest, TItem> {
  endpoint: string;
  method?: 'POST' | 'DELETE';
  /** Use null for streams started explicitly by a user action. */
  request: TRequest | null;
  successMessage?: string;
  errorMessageDefault: string;
  pendingMessage?: string;
  compactDockerComposeOutput?: boolean;
  compactImagePullOutput?: boolean;
  streamFieldIsMetadata?: boolean;
  suppressErrorToast?: boolean;
  onStatus?: (item: TItem) => void;
  getStage?: (item: TItem) => string | undefined;
  unconfirmedMessage?: string;
  // A predicate to check if an item in the stream represents an error
  getError?: (item: TItem) => string | undefined | null;
  getPolicyFinding?: (item: TItem) => string | undefined;
  getMessageSeverity?: (item: TItem) => StreamLogSeverity | undefined | null;
  getCompletionMessage?: (item: TItem) => string | undefined;
  getIsComplete?: (item: TItem) => boolean;
}

const formatBytes = (bytes: number) => {
  if (!bytes || bytes <= 0) return '0 B';
  const k = 1024;
  const sizes = ['B', 'KB', 'MB', 'GB'];
  const i = Math.floor(Math.log(bytes) / Math.log(k));
  return `${parseFloat((bytes / Math.pow(k, i)).toFixed(2))} ${sizes[i]}`;
};

const getProgressBar = (current: number, total: number) => {
  if (!total || total <= 0) return '';
  const size = 15; // Width of the bar
  const progress = Math.min(Math.round((current / total) * size), size);
  return ` [${'='.repeat(Math.max(0, progress - 1))}>${' '.repeat(Math.max(0, size - progress))}]`;
};

type CompactedComposeLine = {
  kind: 'active' | 'history' | 'ignore';
  key?: string;
  deletePrefixes?: string[];
  line?: string;
};

const dockerComposeStatuses = [
  'Pulling fs layer',
  'Download complete',
  'Pull complete',
  'Already exists',
  'Downloading',
  'Extracting',
  'Waiting',
  'Pulling',
  'Pulled',
  'Recreating',
  'Recreated',
  'Creating',
  'Created',
  'Removing',
  'Removed',
  'Starting',
  'Started',
  'Stopping',
  'Stopped',
  'Running',
  'Healthy',
  'Unhealthy',
  'Skipped',
  'Error',
  'Failed',
];

const dockerComposeLinePattern = new RegExp(
  `^\\s*(?:(Network|Volume|Container|Image)\\s+)?(.+?)\\s+(${dockerComposeStatuses.join('|')})(?:\\s+(.*))?\\s*$`,
  'i',
);

const dockerComposeSplitPattern = new RegExp(
  `\\s{2,}(?=(?:(?:Network|Volume|Container|Image)\\s+)?\\S+\\s+(?:${dockerComposeStatuses.join('|')})\\b)`,
  'i',
);

function splitDockerComposeOutput(value: string): string[] {
  return value
    .replace(/\r\n/g, '\n')
    .replace(/\r/g, '\n')
    .split('\n')
    .flatMap((line) => line.split(dockerComposeSplitPattern))
    .map((line) => line.trim())
    .filter(Boolean);
}

function compactDockerComposeLine(value: string): CompactedComposeLine | undefined {
  // Swarm's CLI redraws these lines repeatedly while a Service converges.
  // Share one active row across rollout and verification, retaining the outcome.
  const swarmKey = 'compose:swarm:rollout';
  const rollout = value.match(/^overall progress:\s*(\d+) out of (\d+) tasks\s*$/);
  if (rollout) {
    return { kind: 'active', key: swarmKey, line: `Swarm rollout: ${rollout[1]} of ${rollout[2]} tasks ready.` };
  }
  const verification = value.match(/^verify: Waiting (\d+) seconds? to verify that tasks are stable\.{3}\s*$/);
  if (verification) {
    return { kind: 'active', key: swarmKey, line: `Verifying task stability: ${verification[1]}s remaining...` };
  }
  const converged = value.match(/^verify: Service (\S+) converged\s*$/);
  if (converged) {
    return { kind: 'history', key: swarmKey, line: `Service ${converged[1]} converged.` };
  }
  if (/^\d+\/\d+:\s*$/.test(value)) return { kind: 'ignore' };

  const summary = value.match(/^\[\+\]\s*(.+)$/);
  if (summary) {
    return { kind: 'active', key: 'compose:summary', line: `Docker Compose: ${summary[1].trim()}` };
  }

  const match = value.match(dockerComposeLinePattern);
  if (!match) return undefined;

  const [, resourceType, name, rawStatus, details] = match;
  const status = rawStatus.toLowerCase();
  const keyName = name.trim();

  if (isDockerLayerId(keyName)) {
    const key = `compose:layer:${keyName}`;
    if (status === 'download complete' || status === 'pull complete' || status === 'already exists') {
      return { kind: 'ignore', key };
    }

    if (status === 'pulling fs layer' || status === 'waiting' || status === 'downloading' || status === 'extracting') {
      return { kind: 'active', key, line: formatDockerLayerStatus(keyName, rawStatus, details) };
    }

    return undefined;
  }

  if ((!resourceType || resourceType.toLowerCase() === 'image') && (status === 'pulling' || status === 'pulled')) {
    const key = `compose:image:${keyName}`;
    if (status === 'pulling') {
      return { kind: 'active', key, line: `Pulling image ${keyName}...` };
    }

    return { kind: 'history', key, deletePrefixes: ['compose:layer:'], line: `Pulled image ${keyName}.` };
  }

  if (!resourceType) return undefined;

  const key = `compose:${resourceType.toLowerCase()}:${keyName}`;
  const resource = `${resourceType.toLowerCase()} ${keyName}`;

  switch (status) {
    case 'creating':
    case 'removing':
    case 'starting':
    case 'stopping':
    case 'recreating':
      return { kind: 'active', key, line: `${toPresentParticiple(rawStatus)} ${resource}...` };
    case 'created':
    case 'removed':
    case 'started':
    case 'stopped':
    case 'recreated':
      return { kind: 'history', key, line: `${capitalize(rawStatus)} ${resource}.` };
    case 'running':
    case 'healthy':
      return { kind: 'history', key, line: `${capitalize(resource)} is ${status}.` };
    case 'unhealthy':
    case 'error':
    case 'failed':
      return { kind: 'history', key, line: `${capitalize(resource)} ${status}.` };
    default:
      return undefined;
  }
}

function isDockerLayerId(value: string) {
  return /^[a-f0-9]{12,64}$/i.test(value);
}

function formatDockerLayerStatus(id: string, status: string, details?: string) {
  const shortId = id.slice(0, 12);
  const normalizedStatus = status.toLowerCase();
  const suffix = details?.trim();

  if (normalizedStatus === 'pulling fs layer') return `Preparing layer ${shortId}`;
  if (normalizedStatus === 'waiting') return `Waiting for layer ${shortId}`;
  if (normalizedStatus === 'extracting') return `Extracting layer ${shortId}${suffix ? ` (${suffix})` : ''}`;

  return `Downloading layer ${shortId}${suffix ? ` ${suffix}` : ''}`;
}

function toPresentParticiple(value: string) {
  const lower = value.toLowerCase();
  if (lower.endsWith('ing')) return capitalize(value);
  if (lower.endsWith('e')) return `${capitalize(value.slice(0, -1))}ing`;
  return `${capitalize(value)}ing`;
}

function capitalize(value: string) {
  if (!value) return value;
  return `${value[0].toUpperCase()}${value.slice(1)}`;
}

export function useStreamProgress<TRequest extends PulledStreamProps, TItem>({
  endpoint,
  request,
  successMessage,
  errorMessageDefault,
  pendingMessage,
  compactDockerComposeOutput,
  compactImagePullOutput,
  streamFieldIsMetadata,
  suppressErrorToast,
  onStatus,
  getStage,
  unconfirmedMessage,
  getError,
  getMessageSeverity,
  getPolicyFinding,
  getIsComplete,
  getCompletionMessage,
  method,
}: UseStreamProgressOptions<TRequest, TItem>): StreamProgressState & { start: (input: TRequest) => Promise<void> } {
  const operation = useContext(OperationScope);
  const report = operation?.report;
  const visible = operation?.selected ?? true;
  const [initialRequest] = useState(request);
  const submission = report ? initialRequest : request;
  const nativeStatus = useRef<string | undefined>(undefined);
  const nativeId = useRef<string | undefined>(undefined);
  const [history, setHistory] = useState<StreamLogEntry[]>([]);
  const [warnings, setWarnings] = useState<string[]>([]);
  const [policyFindings, setPolicyFindings] = useState<string[]>([]);
  const [activeItems, setActiveItems] = useState<Map<string, string>>(new Map());
  const [internalError, setInternalError] = useState<string | undefined>();

  const layerUpdates = useRef(new Map<string, PullLayer>());
  const layersChanged = useRef(false);
  const [layers, setLayers] = useState<PullLayer[]>();
  const [stage, setStage] = useState<string>();
  const [failure, setFailure] = useState<'Failed' | 'Cancelled'>();
  const [terminalMessage, setTerminalMessage] = useState<string>();
  const bufferRef = useRef('');
  const abortControllerRef = useRef<AbortController | null>(null);
  const [elapsedMs, setElapsedMs] = useState<number>(0);
  const startRef = useRef<number | null>(null);

  const handleChunkReceived = useCallback(
    (chunk: string) => {
      bufferRef.current += chunk;

      let braceCount = 0;
      let startIndex = -1;
      const newHistory: StreamLogEntry[] = [];
      const newFindings: string[] = [];
      const updatedActive = new Map<string, string>();
      let processedIndex = 0;
      let inString = false;
      let isEscaped = false;
      const activeKeysToDelete = new Set<string>();
      const activePrefixesToDelete = new Set<string>();
      let clearComposeActiveItems = false;
      let isComplete = false;
      let nextStage: string | undefined;
      const addText = (value: string | undefined | null, severity?: StreamLogSeverity | null) => {
        if (!value) return false;
        if (!compactDockerComposeOutput) {
          newHistory.push({ message: value.trimEnd(), severity: severity ?? undefined });
          return true;
        }

        const entries = splitDockerComposeOutput(value);
        if (entries.length === 0) return false;

        for (const entry of entries) {
          const compacted =
            severity === 'error' || severity === 'warning' ? undefined : compactDockerComposeLine(entry);
          if (!compacted) {
            newHistory.push({ message: entry, severity: severity ?? undefined });
            continue;
          }

          if (compacted.kind === 'active' && compacted.key && compacted.line) {
            if (!clearComposeActiveItems) {
              updatedActive.set(compacted.key, compacted.line);
            }
            activeKeysToDelete.delete(compacted.key);
            continue;
          }

          if (compacted.key) {
            activeKeysToDelete.add(compacted.key);
            updatedActive.delete(compacted.key);
          }

          compacted.deletePrefixes?.forEach((prefix) => {
            activePrefixesToDelete.add(prefix);
            for (const key of updatedActive.keys()) {
              if (key.startsWith(prefix)) updatedActive.delete(key);
            }
          });

          if (compacted.line) {
            newHistory.push({ message: compacted.line, severity: severity ?? undefined, composeKey: compacted.key });
          }
        }

        return true;
      };

      for (let i = 0; i < bufferRef.current.length; i++) {
        const char = bufferRef.current[i];

        if (startIndex === -1) {
          if (char === '{') {
            startIndex = i;
            braceCount = 1;
          }
          continue;
        }

        if (inString) {
          if (isEscaped) {
            isEscaped = false;
          } else if (char === '\\') {
            isEscaped = true;
          } else if (char === '"') {
            inString = false;
          }
          continue;
        }

        if (char === '"') {
          inString = true;
        } else if (char === '{') {
          braceCount++;
        } else if (char === '}') {
          braceCount--;
          if (braceCount === 0 && startIndex !== -1) {
            const rawObject = bufferRef.current.substring(startIndex, i + 1);
            processedIndex = i + 1;
            startIndex = -1;
            inString = false;
            isEscaped = false;

            try {
              const item = JSON.parse(rawObject) as TItem & {
                id?: string;
                status?: string;
                progress?: {
                  current?: number;
                  total?: number;
                  units?: string;
                };
                progressMessage?: string;
                stream?: string;
                message?: string;
                type?: string;
                severity?: string | null;
              };
              const native = item as { runId?: string; restoreRunId?: string };
              const run = native.restoreRunId ?? native.runId;
              if (report && run && nativeId.current && run !== nativeId.current) {
                setInternalError('Unexpected operation ID. Check the original run for its result.');
                return true;
              }
              if (run && (nativeId.current !== run || (item.status && nativeStatus.current !== item.status))) {
                nativeId.current = run;
                nativeStatus.current = item.status;
                report?.({ id: run, stage: item.status });
              }
              const { id, status, progress, progressMessage, stream, message, type } = item;
              if (status) onStatus?.(item);
              const errorMessage = getError?.(item);
              const messageSeverity = normalizeStreamLogSeverity(item.severity) ?? getMessageSeverity?.(item);
              const completion = getCompletionMessage?.(item);
              if (completion) setTerminalMessage(completion);
              if (getIsComplete?.(item)) {
                isComplete = true;
              }

              if (errorMessage) {
                if (compactDockerComposeOutput) {
                  clearComposeActiveItems = true;
                  activePrefixesToDelete.add('compose:');
                  for (const key of updatedActive.keys()) {
                    if (key.startsWith('compose:')) updatedActive.delete(key);
                  }
                }
                const cancelled = status === 'Cancelled' || nativeStatus.current === 'Cancelled';
                newHistory.push({ message: errorMessage, severity: cancelled ? undefined : 'error' });
                setInternalError(errorMessage);
                setFailure(cancelled ? 'Cancelled' : 'Failed');
                continue;
              }

              nextStage = getStage?.(item) ?? nextStage;
              if (compactDockerComposeOutput && type === 'CommandCompleted') {
                activePrefixesToDelete.add('compose:');
                for (const key of updatedActive.keys()) {
                  if (key.startsWith('compose:')) updatedActive.delete(key);
                }
              }

              // Docker also sends a text bar per frame. Keep one log entry per phase
              // and sample the latest counters on the sheet's existing clock.
              if (
                compactImagePullOutput &&
                id &&
                status &&
                pullLayerStatus.test(status) &&
                messageSeverity !== 'error' &&
                messageSeverity !== 'warning'
              ) {
                const updates = layerUpdates.current;
                if (updates.get(id)?.status !== status) newHistory.push({ message: `${id}: ${status}` });
                updates.set(id, { id, status, progress });
                if (updates.size > MAX_STREAM_HISTORY_ENTRIES) updates.delete(updates.keys().next().value!);
                layersChanged.current = true;
                continue;
              }

              const policyFinding = getPolicyFinding?.(item);
              if (policyFinding) {
                newFindings.push(policyFinding);
                newHistory.push({
                  message: progressMessage || message || policyFinding,
                  severity: 'warning',
                  policyFinding: true,
                });
                continue;
              }

              // Handle simple log messages
              if (
                addText(progressMessage, messageSeverity) ||
                addText(message, messageSeverity) ||
                (!streamFieldIsMetadata && addText(stream, messageSeverity))
              ) {
                continue;
              }

              if (compactDockerComposeOutput && type === 'CommandCompleted') {
                activePrefixesToDelete.add('compose:');
                continue;
              }

              // Handle Docker/Progress items
              if (id) {
                const lowerStatus = (status || '').toLowerCase();
                const progressCurrent = progress?.current ?? 0;
                const progressTotal = progress?.total ?? 0;
                const progressUnits = progress?.units ?? '';

                // Define what constitutes an "Active" item vs a "Log" item
                const isProgressing =
                  lowerStatus.includes('downloading') ||
                  lowerStatus.includes('extracting') ||
                  lowerStatus.includes('pushing');
                const isFinished =
                  lowerStatus.includes('complete') ||
                  lowerStatus.includes('pull complete') ||
                  lowerStatus.includes('exists');

                // Build the display line
                let line = `${id}: ${status}`;
                if (progressTotal > 0) {
                  line += `${getProgressBar(progressCurrent, progressTotal)} ${formatBytes(progressCurrent)}/${formatBytes(progressTotal)}`;
                } else if (progressCurrent > 0) {
                  line += ` ${progressCurrent}${progressUnits}`;
                }

                if (isFinished) {
                  // If it's done, move to history and remove from active map
                  newHistory.push({ message: line });
                  activeKeysToDelete.add(id);
                } else if (isProgressing) {
                  updatedActive.set(id, line);
                } else {
                  newHistory.push({ message: line });
                }
              } else if (status) {
                newHistory.push({ message: status, severity: messageSeverity ?? undefined });
              }
            } catch {
              // If parse fails, we just skip this object
            }
          }
        }
      }

      bufferRef.current = bufferRef.current.slice(processedIndex);
      if (bufferRef.current.length > MAX_STREAM_BUFFERED_CHARACTERS) {
        bufferRef.current = '';
        setInternalError('Stream output exceeded the maximum buffered message size.');
        abortControllerRef.current?.abort();
        return false;
      }

      // Stage changes survive bounded history eviction and do not depend on log ordering.
      if (nextStage) setStage(nextStage);
      // Preserve diagnostics even when verbose Docker output evicts the original log lines.
      if (newFindings.length) {
        setPolicyFindings((previous) => appendStreamMessages(previous, newFindings));
      }
      if (newHistory.length > 0) {
        const newWarnings = newHistory
          .filter((entry) => entry.severity === 'warning' && !entry.policyFinding)
          .map((entry) => entry.message);
        if (newWarnings.length) setWarnings((previous) => appendStreamMessages(previous, newWarnings));
        setHistory((previous) => {
          const next = [...previous];
          for (const entry of newHistory) {
            const last = next.at(-1);
            if (
              entry.composeKey &&
              last?.composeKey === entry.composeKey &&
              last.message === entry.message &&
              last.severity === entry.severity
            )
              continue;
            next.push(entry);
          }
          return next.slice(-MAX_STREAM_HISTORY_ENTRIES);
        });
      }
      if (updatedActive.size > 0 || activeKeysToDelete.size > 0 || activePrefixesToDelete.size > 0) {
        setActiveItems((prev) => {
          const next = new Map(prev);
          activePrefixesToDelete.forEach((prefix) => {
            for (const key of next.keys()) {
              if (key.startsWith(prefix)) next.delete(key);
            }
          });
          activeKeysToDelete.forEach((key) => next.delete(key));
          updatedActive.forEach((val, key) => next.set(key, val));
          let excess = next.size - MAX_STREAM_HISTORY_ENTRIES;
          for (const key of next.keys()) {
            if (excess-- <= 0) break;
            next.delete(key);
          }
          return next;
        });
      }

      return isComplete;
    },
    [
      compactDockerComposeOutput,
      compactImagePullOutput,
      getError,
      getIsComplete,
      report,
      getStage,
      getCompletionMessage,
      getMessageSeverity,
      getPolicyFinding,
      onStatus,
      streamFieldIsMetadata,
    ],
  );

  const resetTimer = useCallback(() => {
    startRef.current = null;
    layerUpdates.current.clear();
    layersChanged.current = false;
    setLayers(undefined);
    setStage(undefined);
    setFailure(undefined);
    setTerminalMessage(undefined);
    setPolicyFindings((previous) => (previous.length ? [] : previous));
    setWarnings((previous) => (previous.length ? [] : previous));
    setElapsedMs(0);
  }, []);

  const {
    isPending,
    isSuccess,
    error: streamError,
    mutate,
    mutateAsync,
  } = usePulledStream(handleChunkReceived, endpoint, resetTimer, method, suppressErrorToast, nativeId);

  const outcomeError =
    internalError ||
    (streamError ? (streamError as Error).message || errorMessageDefault : undefined) ||
    (isSuccess && getCompletionMessage && !terminalMessage
      ? (unconfirmedMessage ??
        'The stream ended before Citadel confirmed the outcome. Check the workload’s Activities for the result.')
      : undefined);
  const logs = useMemo<StreamLogEntry[]>(() => {
    const activeLogs = Array.from(activeItems.values()).map((message) => ({ message }));
    const combined = [...history, ...activeLogs];
    if (combined.length === 0 && isPending) return [{ message: pendingMessage ?? 'Connecting to the registry…' }];
    if (outcomeError && !combined.some((entry) => entry.message === outcomeError)) {
      return [...combined, { message: outcomeError, severity: 'error' }];
    }
    return combined;
  }, [history, activeItems, isPending, outcomeError, pendingMessage]);

  // A capped browser history cannot support whole-attempt search. Keep
  // draining the original stream while the viewer follows saved output.
  const historyLimited = history.length >= MAX_STREAM_HISTORY_ENTRIES;
  useEffect(() => {
    if (historyLimited) report?.({ historyLimited: true });
  }, [historyLimited, report]);

  // Advisory findings are displayed separately from the operation outcome.
  const hasWarning = warnings.length > 0;

  const code = requestErrorStatus(streamError) ?? 0;
  const operationStatus = outcomeError
    ? (failure ?? (code >= 400 && code < 500 ? 'Failed' : 'Unconfirmed'))
    : isSuccess
      ? 'Succeeded'
      : 'Running';

  useEffect(() => {
    if (!report || (!isPending && !isSuccess && !streamError)) return;
    report({
      status: isPending ? 'Running' : operationStatus,
      ...(stage && { stage }),
      warning: hasWarning,
      error: outcomeError,
    });
  }, [report, stage, isPending, isSuccess, operationStatus, outcomeError, hasWarning, streamError]);

  useEffect(() => {
    if (submission) {
      const controller = new AbortController();
      abortControllerRef.current = controller;
      startRef.current = null;
      // A discarded StrictMode mount must never submit a durable mutation.
      const submit = () => mutate({ ...submission, signal: controller.signal });
      if (report)
        queueMicrotask(() => {
          if (!controller.signal.aborted) submit();
        });
      else submit();
    }
    return () => abortControllerRef.current?.abort();
  }, [mutate, submission, report]);

  useEffect(() => {
    let intervalId: number | undefined;

    if (isPending) {
      if (startRef.current == null) startRef.current = performance.now();
      if (!visible) return;

      intervalId = window.setInterval(() => {
        if (layersChanged.current) {
          setLayers([...layerUpdates.current.values()]);
          layersChanged.current = false;
        }
        setElapsedMs(Math.max(0, performance.now() - (startRef.current ?? 0)));
      }, 100);
    } else if (startRef.current != null) {
      // Include the last partial tick, even for operations shorter than 100 ms.
      setElapsedMs(Math.max(0, performance.now() - startRef.current));
      startRef.current = null;
    }

    return () => {
      if (intervalId) window.clearInterval(intervalId);
    };
  }, [isPending, visible]);

  useEffect(() => {
    if (isSuccess && !outcomeError && successMessage) {
      const message = terminalMessage ?? successMessage;
      if (hasWarning && terminalMessage) toast.warning(message);
      else toast.success(message);
    }
  }, [isSuccess, outcomeError, successMessage, hasWarning, terminalMessage]);

  const status: StreamStatus = useMemo(() => {
    if (isPending) return 'pending';
    if (outcomeError) return 'error';
    if (hasWarning) return 'warning';
    return 'success';
  }, [hasWarning, isPending, outcomeError]);

  return {
    start(input) {
      bufferRef.current = '';
      const controller = new AbortController();
      abortControllerRef.current = controller;
      return mutateAsync({ ...input, signal: controller.signal });
    },
    logs,
    warnings,
    policyFindings,
    layers,
    stage,
    reportedFailure: !!failure,
    operationStatus,
    completionMessage: isSuccess && !outcomeError ? (terminalMessage ?? successMessage) : undefined,
    isPending,
    isSuccess,
    status,
    error: outcomeError,
    elapsedMs,
  };
}

function normalizeStreamLogSeverity(value: string | null | undefined): StreamLogSeverity | undefined {
  const normalized = value?.trim().toLowerCase();
  return normalized === 'info' || normalized === 'success' || normalized === 'warning' || normalized === 'error'
    ? normalized
    : undefined;
}

export function useSaveResource<TInput = any, TResponse = unknown>({
  mode,
  basePath,
  onCreate,
  onUpdate,
  onRefresh,
  entityName = 'Resource',
  extractName,
  getCreatedPath,
}: {
  mode: 'add' | 'edit';
  basePath: string;
  onCreate: (payload: TInput) => Promise<TResponse>;
  onUpdate: (payload: TInput) => Promise<unknown>;
  onRefresh?: () => void;
  entityName?: string;
  extractName?: (payload: TInput, response?: TResponse) => string;
  getCreatedPath?: (id: string) => string;
}) {
  const [isPending, setIsPending] = useState(false);
  const navigate = useNavigate();

  const saveNotice = useContext(SaveNoticeContext);

  const save = async (payload: TInput) => {
    setIsPending(true);
    try {
      const getName = (res?: unknown) => {
        if (extractName) return extractName(payload, res as any);
        const data = (res as any)?.data ?? res ?? payload;
        return data?.name ?? data?.type ?? 'Unknown';
      };

      let savedName = getName();

      if (mode === 'edit') {
        const response = await onUpdate(payload);
        onRefresh?.();
        if (response && typeof response === 'object' && 'data' in response && saveNotice?.current?.(response.data))
          return;
      } else {
        const response = await onCreate(payload);
        const resourceId = (response as any)?.id ?? (response as any)?.data?.id;
        savedName = getName(response);

        if (resourceId) {
          navigate(getCreatedPath?.(resourceId) ?? `/${basePath}/edit/${resourceId}`);
        }
      }

      toast.success(`${entityName} "${savedName}" saved successfully`);
    } finally {
      setIsPending(false);
    }
  };

  return { save, isPending };
}
