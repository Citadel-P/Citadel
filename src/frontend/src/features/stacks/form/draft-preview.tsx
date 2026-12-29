import { useState, type ReactNode } from 'react';
import { FileCode2, Settings } from 'lucide-react';
import type { StackFileView } from '@/api/generated/api.types';
import { WorkloadFileTabs } from '@/components/custom/workload-file-editor';
import { FileDraftDiff } from '@/components/custom/workload-files';
import { MonacoDiff } from '@/lib/monaco';
import { sameWorkloadFiles } from '@/lib/use-workload-draft';
import type { StackInput } from './form';

export function DraftPreviewTabs({
  files,
  initial,
  settings,
  children,
}: {
  files: string[];
  initial?: string;
  settings: ReactNode;
  children: (path: string) => ReactNode;
}) {
  const [tab, setTab] = useState<string>();
  const items = settings ? [...files, ''] : files;
  const selected =
    tab != null && items.includes(tab) ? tab : initial != null && items.includes(initial) ? initial : items[0];
  return (
    <>
      {items.length > 1 && (
        <WorkloadFileTabs
          tabs={items.map((path) => ({
            name: path || 'Stack settings',
            icon: path ? FileCode2 : Settings,
            selected: path === selected,
          }))}
          onSelect={(index) => setTab(items[index])}
        />
      )}
      {selected ? children(selected) : settings}
    </>
  );
}

// File text is compared in its own tab. Keep order, location and interpolation changes visible.
export function previewSettings({ files, spec, ...settings }: StackInput) {
  const {
    composeFile: _compose,
    fileSetId: _fileSetId,
    files: _attachments,
    ...configuration
  } = { composeFile: undefined, ...spec };
  return {
    ...settings,
    spec: configuration,
    ...(files?.length && { files: files.map(({ path, kind, project }) => ({ path, kind, project })) }),
  };
}

type Props = {
  stackId: string;
  saved: StackFileView[];
  files: StackFileView[];
  canReveal: boolean;
  compose?: string | null;
  draft?: string | null;
  settings: ReactNode;
};

export function StackDraftPreview({ stackId, saved, files, canReveal, compose, draft, settings }: Props) {
  const changed = new Map<string, ReactNode>();
  if (draft != null && draft !== compose) {
    changed.set(
      'compose.yml',
      <MonacoDiff
        title="Saved Compose file → Draft"
        format="text"
        language="yaml"
        original={compose ?? ''}
        modified={draft}
      />,
    );
  }
  // A rename keeps its revision. A blind replacement only keeps the path.
  const remaining = new Set(saved);
  const pairs = files.map((after) => {
    const before = saved.find((file) => (after.revision ? file.revision === after.revision : file.path === after.path));
    if (before) remaining.delete(before);
    return { before, after };
  });
  const removed = [...remaining].map((before) => ({ before, after: undefined }));
  let firstPublic: string | undefined;
  for (const { before, after } of [...pairs, ...removed]) {
    const path = (after ?? before)!.path;
    if (before && after && sameWorkloadFiles([{ ...before, path: after.path, project: after.project }], [after]))
      continue;
    const privateFile = before?.kind === 'Environment' || after?.kind === 'Environment';
    if (!privateFile) firstPublic ??= path;
    changed.set(
      path,
      privateFile && !canReveal ? (
        <p role="status">Comparing this file requires permission to reveal private environment files.</p>
      ) : (
        <FileDraftDiff key={JSON.stringify([path, before?.revision])} stackId={stackId} before={before} after={after} />
      ),
    );
  }
  return (
    <DraftPreviewTabs
      files={[...changed.keys()]}
      initial={changed.has('compose.yml') ? 'compose.yml' : (firstPublic ?? (settings ? '' : undefined))}
      settings={settings}>
      {(path) => changed.get(path)}
    </DraftPreviewTabs>
  );
}
