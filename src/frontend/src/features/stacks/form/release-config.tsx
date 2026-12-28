import { useEffectEvent, useLayoutEffect, useState, type ReactNode } from 'react';
import { FileCode2, LockKeyhole, Settings } from 'lucide-react';
import type { StackReleaseFileView, StackReleaseView, StackView } from '@/api/generated/api.types';
import { StateBadge } from '@/components/custom/state-badge';
import { WorkloadFileTabs } from '@/components/custom/workload-file-editor';
import { useFormDraftKey } from '@/lib/form-drafts';
import { useMutate } from '@/lib/hooks';
import { MonacoDiff, MonacoEditor } from '@/lib/monaco';
import { requestErrorMessage } from '@/lib/request-error';
import { hasCapabilities } from '@/lib/resource-capabilities';
import { serializeData } from '@/lib/serialize-data';

function releaseSettings(spec: StackView['spec']) {
  if (spec?.$type !== 'Host') return spec;
  // These observations describe the live host, not the saved configuration.
  const {
    applied: _applied,
    changedFiles: _files,
    sourceProblem: _problem,
    needsContainerReview: _review,
    ...settings
  } = spec;
  return settings;
}

function snapshot({ platformId, spec, resourceBindings, source }: StackReleaseView) {
  return serializeData(
    {
      platformId,
      spec: releaseSettings(spec),
      resourceBindings,
      ...(spec.$type === 'Git' && source?.resolvedCommitSha && { resolvedCommitSha: source.resolvedCommitSha }),
    },
    'yaml',
    { sortKeys: true },
  );
}

type Preview = { stack: StackView; release: StackReleaseView; base?: StackReleaseView };

export function StackReleaseConfig({ stack, release, base }: Preview) {
  const scope = useFormDraftKey(stack.id);
  const title = base ? `Release v${base.version} → Release v${release.version}` : 'Configuration snapshot';
  const config = base ? (
    <MonacoDiff title={title} original={snapshot(base)} modified={snapshot(release)} format="text" language="yaml" />
  ) : (
    <MonacoEditor readOnly folding className="mx-0" title={title} value={snapshot(release)} />
  );
  if (release.spec.$type !== 'Host') return config;
  const caps = stack.capabilities;
  if (
    !caps?.canRevealPrivateEnvFiles ||
    !hasCapabilities(stack, ['canViewReleases', 'canWrite', 'canViewResourceBindings'])
  )
    return (
      <>
        <p className="text-sm text-muted-foreground">Private file access is required to preview Host file contents.</p>
        {config}
      </>
    );
  return (
    <HostReleaseFiles
      key={JSON.stringify([scope, stack.id, release.id, release.version, base?.id, base?.version])}
      stack={stack}
      release={release}
      base={base}
      title={title}>
      {config}
    </HostReleaseFiles>
  );
}

function HostReleaseFiles({ stack, release, base, title, children }: Preview & { title: string; children: ReactNode }) {
  const { savePrivate } = useMutate('compareStackReleaseFiles', { meta: { suppressErrorToast: true } });
  // Undefined requests the default file. Null selects the configuration tab.
  const [path, setPath] = useState<string | null>();
  const [files, setFiles] = useState<StackReleaseFileView[]>([]);
  const [error, setError] = useState('');
  const load = useEffectEvent((signal: AbortSignal) =>
    savePrivate({
      stackId: stack.id,
      data: { platformId: release.platformId, releaseId: release.id, baseReleaseId: base?.id, path },
      params: { signal },
    })
      .then(({ data }) => {
        if (signal.aborted) return;
        setFiles(data);
        if (!data.some((f) => f.content != null || f.original != null)) setPath(null);
      })
      .catch((e) => {
        if (signal.aborted) return;
        setPath(null);
        setError(requestErrorMessage(e));
      }),
  );
  useLayoutEffect(() => {
    if (path === null) return;
    const controller = new AbortController();
    void load(controller.signal);
    return () => controller.abort();
  }, [path]);
  const active = files.find((f) => f.original != null || f.content != null);
  const language = active?.role === 'compose' ? 'yaml' : 'key_value';
  const status = !base ? '' : active?.original == null ? ' · Added' : active.content == null ? ' · Removed' : '';
  return (
    <div className="min-w-0">
      {files.length > 0 && (
        <WorkloadFileTabs
          tabs={[
            ...files.map((f) => ({
              name: f.path,
              icon: f.role === 'compose' ? FileCode2 : LockKeyhole,
              selected: f.path === (active?.path ?? path),
              status: f.changed && <StateBadge tone="warning" value="Changed" className="min-h-5 px-1.5 py-0" />,
            })),
            { name: 'Configuration', icon: Settings, selected: path === null },
          ]}
          onSelect={(index) => {
            const next = files[index]?.path ?? null;
            if (next === active?.path || next === path) return;
            setFiles(files.map(({ path, role, changed }) => ({ path, role, changed })));
            setError('');
            setPath(next);
          }}
        />
      )}
      {error && <p role="alert">Could not open release files. {error}</p>}
      {path === null || error ? (
        children
      ) : !active ? (
        <p role="status">Loading release files…</p>
      ) : base ? (
        <MonacoDiff
          key={active.path}
          title={title + status}
          original={active.original ?? ''}
          modified={active.content ?? ''}
          language={language}
          format="text"
        />
      ) : (
        <MonacoEditor
          key={active.path}
          readOnly
          folding
          className="mx-0"
          language={language}
          title={active.path}
          value={active.content ?? ''}
        />
      )}
    </div>
  );
}
