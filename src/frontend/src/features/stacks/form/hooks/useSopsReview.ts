import { useCallback, useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { HostFilesView, StackFileView, StackSpec, StackSpecView } from '@/api/generated/api.types';
import { areValuesEqual } from '@/components/custom/form-builder';
import type { ResourceResponse } from '@/api/types';
import { useSopsAvailability } from '@/features/instance/tools';
import { isEncryptedEnvironment } from '@/lib/compose-files';
import { fileForSave } from '@/lib/file-bindings';
import { useMutate } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';

type Config = NonNullable<StackSpec['sops']>;
type Mapping = Config['files'][number];
type Review = ResourceResponse<'reviewStackSops'>['data'];
type SopsInputs = {
  platformId?: string | null;
  stackId?: string;
  rowVersion: number;
  spec: StackSpec;
  commit?: string | null;
  files?: StackFileView[];
  host?: HostFilesView;
  reselect?: () => void;
  appliedGitCommit?: string | null;
  onTestStart?: () => void;
  editingHost: boolean;
  canMap?: boolean;
  mode: 'files' | 'import' | 'edit' | 'test';
  sourceEdited?: boolean;
  moving?: boolean;
  previouslyProtected?: boolean;
  access: number;
  permitted: boolean;
  disabled: boolean;
};

// FormBuilder can retain reverted fields. Compare the effective inputs before
// requiring a new review. Host preview aliases are derived, never persisted in the draft.
const sourceFields = [
  'composeFile',
  'composePaths',
  'composeEnvFilesFromRepo',
  'additionalEnvFileFromRepo',
  'gitRepoId',
  'branch',
  'commitSha',
  'workingDirectory',
  'envFilePath',
  'sops',
  'host',
];

export function sopsDraft(original: StackSpecView | undefined, patch?: Partial<StackSpec>) {
  const saved: Record<string, unknown> = { ...original };
  const draft: Record<string, unknown> = patch ?? {};
  const changed = (key: string) => key in draft && !areValuesEqual(saved[key], draft[key]);
  const config = patch && 'sops' in patch ? patch.sops : original?.sops;
  const aliases = config?.files?.filter((file) => file.useAs && file.useAs !== file.path);
  return {
    sourceEdited: sourceFields.some(changed),
    mappingChanged: changed('sops'),
    aliases: aliases?.length ? aliases : undefined,
  };
}

export function pendingSops(files: Mapping[], credentialId: string | null = null): Config {
  return { files, credentialId, approval: null, materialRevision: null };
}

const projectInput = (role: string) => role === 'project' || role === 'both';

export function sopsDestination(spec: StackSpec, platformId?: string | null, target?: string | null) {
  if (spec.$type === 'Git') return spec.gitRepoId ? 'git:' + spec.gitRepoId : undefined;
  if (!platformId) return undefined;
  if (spec.$type === 'WebEditor') return 'web:' + platformId;
  return target ? 'host:' + platformId + ':' + target : undefined;
}

// Only opaque generations are used as React keys. Never serialize private
// draft bodies into keys, query caches or the ordinary FormBuilder patch.
function useSourceReview(props: SopsInputs, canInspect: boolean, directory?: string) {
  const { spec, mode, commit, stackId, platformId, rowVersion, access, permitted, host, files } = props;
  const config = spec.sops;
  const git = spec.$type === 'Git' ? spec : undefined;
  const target = sopsDestination(spec, platformId, host?.target);
  const hooks = [spec.preDeploy, spec.postDeploy].some((hook) => !!hook?.commands?.length);
  const [attempt, retry] = useState(0);
  const source = JSON.stringify([
    platformId,
    stackId,
    rowVersion,
    access,
    permitted,
    canInspect,
    hooks,
    spec.$type,
    target,
    spec.fileSetId,
    spec.envFilePath,
    spec.projectName,
    spec.$type === 'Host' && spec.host,
    host?.revision,
    host?.project,
    git?.branch,
    git?.composePaths,
    git?.composeEnvFilesFromRepo,
    git?.additionalEnvFileFromRepo,
    directory,
    commit,
    mode,
    // Only Config can display previously approved references. In Bindings,
    // changing the credential reuses the file revision and always retests.
    mode === 'files' && config?.credentialId,
    mode === 'files' && config?.approval,
    config?.files,
    attempt,
  ]);
  const compose = canInspect && spec.$type === 'WebEditor' ? spec.composeFile : undefined;
  const draft = canInspect ? files : undefined;
  const [previous, setPrevious] = useState({ source, compose, draft, generation: 0 });
  const changed = previous.source !== source || previous.compose !== compose || previous.draft !== draft;
  const generation = changed ? previous.generation + 1 : previous.generation;
  if (changed) setPrevious({ source, compose, draft, generation });
  const { savePrivate } = useMutate('reviewStackSops', { meta: { suppressErrorToast: true } });
  const [review, setReview] = useState<{ generation: number; data?: Review; error?: string }>();
  const current = review?.generation === generation ? review : undefined;
  const inspect = (signal: AbortSignal, test: boolean) =>
    savePrivate({
      data: {
        platformId: platformId!,
        ...(stackId && { stackId, rowVersion }),
        spec: {
          ...spec,
          ...(git && { commitSha: commit, webhook: undefined }),
          ...(files && { files: files.map(fileForSave) }),
          ...(host &&
            spec.$type === 'Host' && {
              host: stackId ? { ...spec.host, target: spec.host.target || host.target || undefined } : spec.host,
              projectName: host.project || spec.projectName,
              revision: host.revision,
            }),
        },
        test,
        revision: test ? current?.data?.revision : undefined,
      },
      params: { signal },
    });
  const discover = useEffectEvent(async (signal: AbortSignal) => {
    try {
      const { data } = await inspect(signal, false);
      if (!signal.aborted) setReview({ generation, data });
    } catch (e) {
      if (!signal.aborted) setReview({ generation, error: requestErrorMessage(e) });
    }
  });
  useLayoutEffect(() => {
    if (!canInspect) return;
    const controller = new AbortController();
    const timer = setTimeout(() => void discover(controller.signal), 300);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [generation, canInspect]);

  return { current, generation, inspect, retry: () => retry((n) => n + 1), hooks, target };
}

// Discovery never opens a credential. Bindings and Config use the same file selection.
function useSopsFiles(props: SopsInputs, known: Set<string>) {
  const {
    stackId,
    platformId,
    host,
    spec,
    commit,
    files,
    appliedGitCommit,
    editingHost,
    mode,
    sourceEdited,
    moving,
    permitted,
    disabled,
  } = props;
  const bindLater = mode === 'files';
  const config = spec.sops;
  const git = spec.$type === 'Git' ? spec : undefined;
  const directory = (git?.workingDirectory ?? git?.composePaths?.[0]?.split('/').slice(0, -1).join('/'))?.replace(
    /^(\.\/)+|\/+$/g,
    '',
  );
  const prefix = directory && directory !== '.' ? directory + '/' : '';
  const uploads = useMemo(
    () => (files ?? []).filter((f) => isEncryptedEnvironment(f)).map((f) => prefix + f.path),
    [files, prefix],
  );
  // A successful deployment already checked these exact Git inputs. Discovery
  // is still needed for new sources, unconfirmed revisions and file changes.
  const inspectGit = commit !== appliedGitCommit || sourceEdited || !!config || !!files;
  // Host edits stay in the local editor. Config can still use approved
  // references for the same on-disk revision, without testing a draft.
  const canInspect =
    permitted &&
    !!platformId &&
    !disabled &&
    !moving &&
    (!editingHost || (bindLater && !!stackId && !!config?.approval)) &&
    !!(
      (git && inspectGit && git.branch && git.gitRepoId && commit && git.composePaths?.length) ||
      (spec.$type === 'WebEditor' && (config || uploads.length)) ||
      (host && !host.problem && (config || known.size))
    );
  const source = useSourceReview(props, canInspect, directory);
  const { current } = source;
  const canReview = canInspect && !editingHost;
  const rows = current?.data?.files ?? [];
  const detected = new Set([...known, ...uploads, ...rows.filter((f) => f.encrypted).map((f) => f.path)]);
  const selected: Mapping[] = [...(config?.files ?? [])];
  for (const path of detected) if (!selected.some((f) => f.path === path)) selected.push({ path });
  // Compose probes an optional .env even for plain projects. Only offer
  // optional mappings when the Stack already uses encrypted inputs.
  const missingPaths = new Set<string>();
  for (const file of host?.files ?? []) {
    if (!file.present && (file.role === 'env_file' || file.role === 'project') && (file.required || selected.length)) {
      missingPaths.add(file.path);
    }
  }
  for (const row of rows) {
    if (row.missing && (row.required || selected.length)) missingPaths.add(row.path);
  }
  for (const item of selected) {
    missingPaths.delete(item.path);
    if (item.useAs) missingPaths.delete(item.useAs);
  }
  const missing = [...missingPaths];
  const newFiles = selected.length > (config?.files.length ?? 0);
  const unused = uploads.filter((path) => current?.data && !rows.some((row) => row.path === path));
  return { ...source, canReview, directory, prefix, uploads, rows, detected, selected, newFiles, missing, unused };
}

function useSopsVerification(props: SopsInputs, review: ReturnType<typeof useSopsFiles>) {
  const { permitted, onTestStart, spec, stackId, previouslyProtected = !!spec.sops?.approval, editingHost } = props;
  const { generation, inspect, current, hooks, target, canReview, unused, newFiles, selected } = review;
  const config = spec.sops;
  const bindLater = props.mode === 'files';
  const credential = config?.credentialId ?? undefined;
  const availability = useSopsAvailability(!bindLater && permitted && !!target && !!selected.length);
  const tool = availability.isError ? undefined : availability.data?.data;
  const [material, setMaterial] = useState<number>();
  const [test, setTest] = useState<{ key: string; data?: Review; error?: string }>();
  // Keep the result local until Save. Never copy approval or discovered names
  // into a FormBuilder draft or let a stale request authorize a different key.
  const testKey = JSON.stringify([
    generation,
    credential,
    tool?.revision,
    tool?.ready,
    material,
    config?.approval,
    config?.materialRevision,
  ]);
  if (test && test.key !== testKey) setTest(undefined);
  const controller = useRef<AbortController>(undefined);
  useLayoutEffect(() => () => controller.current?.abort(), [testKey]);
  const tested = test?.key === testKey ? test : undefined;
  const verified = tested?.data;
  const testing = !!tested && !verified && !tested.error;
  const rotated =
    !editingHost && material != null && config?.materialRevision != null && material !== config.materialRevision;
  const needsReview =
    !!stackId && previouslyProtected && (!config?.approval || current?.data?.needsReview || rotated) && !verified;
  const setup = !!selected.length && (!credential || newFiles);
  const [selection, setSelection] = useState<{ generation: number; credential: string; tool?: string | null }>();
  const revisionChanged = useCallback((revision?: number) => {
    setMaterial(revision);
    if (!revision) setSelection(undefined);
  }, []);
  const eligible = canReview && !setup && !hooks && !unused.length && !!tool?.ready;
  const pending =
    eligible &&
    !current?.error &&
    selection?.generation === generation &&
    selection.credential === credential &&
    selection.tool === tool?.revision;
  if (selection && !pending) setSelection(undefined);
  const canTest = eligible && !!material && !!current?.data;
  const check = async () => {
    controller.current?.abort();
    const request = new AbortController();
    controller.current = request;
    setTest({ key: testKey });
    try {
      const { data } = await inspect(request.signal, true);
      if (!request.signal.aborted) setTest({ key: testKey, data });
    } catch (e) {
      if (!request.signal.aborted) setTest({ key: testKey, error: requestErrorMessage(e) });
    }
  };
  // A picker selection or the row's Test access action authorizes one test.
  // Restoring a draft, opening Bindings or refreshing metadata never opens the key.
  const verifySelection = useEffectEvent(() => {
    onTestStart?.();
    setSelection(undefined);
    void check();
  });
  const requested = !!onTestStart;
  useLayoutEffect(() => {
    if ((!pending && !requested) || !canTest) return;
    // Allow a superseding render or unmount to cancel before using the credential.
    let active = true;
    queueMicrotask(() => {
      if (active) verifySelection();
    });
    return () => {
      active = false;
    };
  }, [pending, requested, canTest, testKey]);
  function select(id: string) {
    if (!setup && credential === id) {
      if (canTest) void check();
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
    setup,
    canTest,
    testing,
    error: tested?.error,
    verified,
    needsReview,
    rotated,
    select,
    check,
  };
}

export function useSopsReview(inputs: SopsInputs) {
  // A linked Host can gain encrypted inputs without a Stack settings patch.
  // Offer only the files Compose uses, once per path, until the first binding
  // is saved. Never expand an existing selection or reuse its approval.
  const paths = new Set(
    inputs.host?.files
      .filter((f) => f.present && f.encrypted && (f.role === 'project' || f.role === 'env_file'))
      .map((f) => f.path),
  );
  const props =
    inputs.spec.$type === 'Host' &&
    inputs.stackId &&
    !inputs.spec.sops &&
    paths.size &&
    !inputs.sourceEdited &&
    !inputs.editingHost &&
    inputs.mode !== 'import'
      ? { ...inputs, spec: { ...inputs.spec, sops: pendingSops([...paths].map((path) => ({ path }))) } }
      : inputs;
  const { stackId, spec, files, permitted, moving = false, editingHost, sourceEdited } = props;
  const config = spec.sops;
  const bindLater = props.mode === 'files';
  const inFiles = bindLater || props.mode === 'import';
  const review = useSopsFiles(props, paths);
  const { canReview, hooks, current, prefix, uploads, selected, newFiles, rows, unused } = review;
  const verification = useSopsVerification(props, review);
  const { credential, pending, testing, setup, needsReview, verified, canTest, rotated, material } = verification;
  // Config never opens the credential. Core can attribute references covered
  // by a saved approval even when the explicit test ran in the Bindings tab.
  const projectReview =
    verified ?? (bindLater && stackId && config?.approval && !current?.data?.needsReview ? current?.data : undefined);
  const names =
    projectReview &&
    new Map(
      projectReview.files.flatMap((file) => {
        const keys = verified ? file.names : file.referencedNames;
        return file.encrypted && projectInput(file.role) && keys ? [[file.path, keys] as const] : [];
      }),
    );
  // Files may be stored without authority to decrypt them. Never carry the
  // previous approval over to a different file list or set of consumers.
  const pendingFiles = !!stackId && newFiles && !files && !sourceEdited;
  const unbound =
    bindLater &&
    selected.length &&
    permitted &&
    !moving &&
    !editingHost &&
    !pendingFiles &&
    (!stackId ||
      newFiles ||
      (credential && !config?.approval) ||
      (credential && current?.data?.needsReview && (!!files || sourceEdited)))
      ? pendingSops(selected)
      : undefined;
  const withEncryptedFiles = useCallback((spec: StackSpec) => (unbound ? { ...spec, sops: unbound } : spec), [unbound]);
  // Structural discovery also supplies editor hints. Only gate a save on
  // that read when it would change the inputs or their credential.
  const reviewingInputs = !bindLater || !stackId || sourceEdited || !!files;
  const blocked =
    !!unused.length ||
    (!!selected.length && (hooks || (reviewingInputs && canReview && !current?.data))) ||
    (bindLater
      ? (spec.$type === 'Git' && reviewingInputs && canReview && !current) || (!!unbound && !canReview)
      : pending ||
        testing ||
        setup ||
        !!needsReview ||
        (!!selected.length && !config?.approval && (!canTest || !!verification.error)));
  return {
    panel: {
      mode: props.mode,
      bindLater,
      inFiles,
      stackId,
      source: spec.$type,
      commit: props.commit,
      previouslyProtected: props.previouslyProtected ?? !!config?.approval,
      connected: !!config?.approval,
      reselect: props.reselect,
      canMap: props.canMap ?? true,
      permitted,
      moving,
      editingHost,
      locked: !permitted || props.disabled || editingHost || testing || moving || (!inFiles && newFiles),
      pendingFiles,
      unbound: !!unbound,
      // Expose display data and user actions. Keep the private request and
      // approval inside this hook, even after a successful credential test.
      verification: {
        ...verification,
        verified: verified && {
          revision: verified.revision,
          keys: verified.files.reduce((count, file) => count + (file.encrypted ? file.names.length : 0), 0),
        },
      },
      review: {
        target: review.target,
        generation: review.generation,
        retry: review.retry,
        ready: !!current?.data,
        error: current?.error,
        hooks,
        selected,
        newFiles,
        unused,
        missing: review.missing,
        entries: selected.map(({ path, useAs }) => {
          const row = (verified?.files ?? rows).find((file) => file.path === path);
          return {
            path,
            useAs,
            removable: !!useAs || (!review.detected.has(path) && !!current),
            usage: row && { project: projectInput(row.role), services: row.services },
          };
        }),
      },
    },
    needsSave: !!verified && (verified.needsReview || rotated),
    verified:
      verified?.approval && config ? { ...config, approval: verified.approval, materialRevision: material } : undefined,
    unbound,
    withEncryptedFiles,
    blocked,
    hasEncryptedUploads: !!uploads.length,
    names,
    directory: review.directory,
    projectPaths: [
      ...rows.filter((f) => projectInput(f.role) && !f.missing).map((f) => f.path),
      ...selected.map((item) => item.useAs || item.path),
    ],
    removedFiles(before: StackFileView[], after: StackFileView[]) {
      if (!config) return {};
      const removed = before.filter((file) => !after.some((f) => f.path === file.path));
      const files = config.files.filter((file) => !removed.some((f) => prefix + f.path === file.path));
      if (files.length === config.files.length) return {};
      return {
        spec: { $type: spec.$type, sops: files.length ? { ...config, files, approval: null } : null } as StackSpec,
      };
    },
    attachments: {
      moving,
      restricted: !permitted,
      servicePaths:
        current?.data &&
        rows.filter((f) => f.role === 'env_file' && f.path.startsWith(prefix)).map((f) => f.path.slice(prefix.length)),
      files: selected
        .filter((f) => f.path.startsWith(prefix))
        .map((f) => ({ ...f, path: f.path.slice(prefix.length) })),
      names:
        names &&
        new Map(
          [...names]
            .filter(([path]) => path.startsWith(prefix))
            .map(([path, keys]) => [path.slice(prefix.length), keys]),
        ),
    },
  };
}
