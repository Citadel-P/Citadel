import type { ReactNode } from 'react';
import type { StackReleaseView, StackView } from '@/api/generated/api.types';
import { StackFileComparison } from '@/components/custom/stack-file-comparison';
import { useFormDraftKey } from '@/lib/form-drafts';
import { useMutate } from '@/lib/hooks';
import { MonacoDiff, MonacoEditor } from '@/lib/monaco';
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
  return (
    <StackFileComparison
      title={title}
      comparing={!!base}
      loadFile={(path, signal) =>
        savePrivate({
          stackId: stack.id,
          data: { platformId: release.platformId, releaseId: release.id, baseReleaseId: base?.id, path },
          params: { signal },
        })
      }>
      {children}
    </StackFileComparison>
  );
}
