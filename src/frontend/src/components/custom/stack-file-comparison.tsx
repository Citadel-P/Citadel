import { useEffectEvent, useLayoutEffect, useState, type ReactNode } from 'react';
import { FileCode2, FileText, LockKeyhole, Settings } from 'lucide-react';
import type { StackReleaseFileView } from '@/api/generated/api.types';
import { TabActions } from './tab-actions';
import { StateBadge } from '@/components/custom/state-badge';
import { languageFor, WorkloadFileTabs } from '@/components/custom/workload-file-editor';
import { MonacoDiff, MonacoEditor } from '@/lib/monaco';
import { requestErrorMessage } from '@/lib/request-error';

type Props = {
  title?: string;
  comparing: boolean;
  activityView?: 'update' | 'deployment';
  loadFile: (path: string | undefined, signal: AbortSignal) => Promise<{ data: StackReleaseFileView[] }>;
  children?: ReactNode;
  unavailable?: ReactNode;
};

function changeStatus(changed?: boolean) {
  return changed
    ? { hint: 'Changed', status: <StateBadge tone="warning" value="Changed" className="min-h-5 px-1.5 py-0" /> }
    : {};
}

export function StackFileComparison({ title, comparing, activityView, loadFile, children, unavailable }: Props) {
  // Undefined requests the default file. Null selects the configuration tab.
  const [path, setPath] = useState<string | null>();
  const [files, setFiles] = useState<StackReleaseFileView[]>([]);
  const [error, setError] = useState('');
  const load = useEffectEvent((signal: AbortSignal) =>
    loadFile(path ?? undefined, signal)
      .then(({ data }) => {
        if (signal.aborted) return;
        const loaded = data.some((f) => f.content != null || f.original != null);
        setFiles(activityView && !loaded ? [] : data);
        if (!loaded) setPath(null);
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
  if (unavailable && path === null && (error || files.length === 0))
    return (
      <>
        {unavailable}
        {children}
      </>
    );
  const active = files.find((f) => f.original != null || f.content != null);
  const updating = activityView === 'update';
  const changesOnly = activityView && comparing;
  const visible = changesOnly ? files.filter((file) => file.changed) : files;
  function select(next: string | null) {
    if (next === active?.path || next === path) return;
    setFiles(files.map(({ path, role, changed }) => ({ path, role, changed })));
    setError('');
    setPath(next);
  }
  // Snapshot may be on an unchanged file when the user switches to Changes.
  // Keep the loaded text when it is still relevant, otherwise open the first diff.
  if (files.length && !visible.length)
    return children || <p className="text-sm text-muted-foreground">No configuration changes recorded.</p>;
  const selectedVisible = path === null ? !!children : visible.some((file) => file.path === (active?.path ?? path));
  if (changesOnly && visible.length && !selectedVisible) {
    select(visible[0].path);
  }
  const language =
    active?.role === 'compose' ? 'yaml' : active?.role === 'config' ? languageFor(active.path) : 'key_value';
  const status = !comparing ? '' : active?.original == null ? 'Added' : active.content == null ? 'Removed' : '';
  return (
    <div className={activityView === 'deployment' ? 'flex min-w-0 flex-col gap-2' : 'min-w-0'}>
      {files.length > 0 && (
        <div className={updating ? 'flex min-w-0 items-center gap-3 border-b bg-muted/20' : 'contents'}>
          <WorkloadFileTabs
            className={updating ? 'min-w-0 flex-1 border-b-0 bg-transparent' : undefined}
            tabs={[
              ...visible.map((f) => ({
                name: f.path,
                icon: f.role === 'compose' ? FileCode2 : f.role === 'config' ? FileText : LockKeyhole,
                selected: f.path === (active?.path ?? path),
                ...changeStatus(!activityView && f.changed),
              })),
              ...(children ? [{ name: 'Configuration', icon: Settings, selected: path === null }] : []),
            ]}
            onSelect={(index) => select(visible[index]?.path ?? null)}
          />
          {updating && (
            <span className="shrink-0 pr-3 text-xs text-muted-foreground">
              {visible.length === 1 ? '1 file changed' : `${visible.length} files changed`}
            </span>
          )}
        </div>
      )}
      {error && <p role="alert">Could not open release files. {error}</p>}
      {path === null || error ? (
        children
      ) : !active ? (
        <p role="status">{unavailable ? 'Loading files…' : 'Loading release files…'}</p>
      ) : comparing ? (
        <MonacoDiff
          key={active.path}
          title={[title, status].filter(Boolean).join(' · ')}
          layoutSlot={activityView === 'deployment' ? TabActions : undefined}
          original={active.original ?? ''}
          modified={active.content ?? ''}
          language={language}
          format="text"
        />
      ) : active.content == null ? (
        <p className="text-sm text-muted-foreground">This file was removed.</p>
      ) : (
        <MonacoEditor
          key={active.path}
          readOnly
          folding
          className="mx-0"
          language={language}
          title={unavailable ? title : active.path}
          value={active.content}
        />
      )}
    </div>
  );
}
