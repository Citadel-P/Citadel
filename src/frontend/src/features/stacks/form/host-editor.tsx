import { useLayoutEffect, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { HostFileView, HostSaveView, HostDocumentView } from '@/api/generated/api.types';
import { AlertMessage } from '@/components/custom/alert-message';
import { Button } from '@/components/ui/button';
import { MonacoDiff, MonacoEditor } from '@/lib/monaco';
import { requestErrorStatus } from '@/lib/request-error';
import { useMutate } from '@/lib/hooks';

type Opened = { fileId: string; file: HostFileView; draft: string; current?: HostFileView };

export function HostEditor({
  stackId,
  documents,
  pendingSave,
  onPendingChange,
  onMissingSave,
}: {
  stackId: string;
  documents: HostDocumentView[];
  pendingSave?: string;
  onPendingChange: (operation: string | undefined) => void;
  onMissingSave: () => void;
}) {
  const client = useQueryClient();
  const open = useMutate('openHostStackFile');
  const save = useMutate('saveHostStackFile');
  const status = useMutate('getHostStackSave');
  const resolve = useMutate('resolveHostStackSave');
  const [resolution, setResolution] = useState<HostSaveView>();
  const [opened, setOpened] = useState<Opened>();
  const [result, setResult] = useState<HostSaveView>();
  const [busy, setBusy] = useState(false);
  const [conflict, setConflict] = useState(false);
  const controller = useRef<AbortController | null>(null);
  const [recoveryConflict, setRecoveryConflict] = useState(false);
  function clear() {
    controller.current?.abort();
    controller.current = null;
    setOpened(undefined);
    setResolution(undefined);
    setResult(undefined);
    setConflict(false);
    setBusy(false);
    setRecoveryConflict(false);
  }
  useLayoutEffect(() => () => controller.current?.abort(), []);

  async function run(task: (signal: AbortSignal) => Promise<void>, checkingPending = false) {
    controller.current?.abort();
    const next = new AbortController();
    controller.current = next;
    setBusy(true);
    setRecoveryConflict(false);
    try {
      await task(next.signal);
    } catch (error) {
      if (next.signal.aborted) return;
      const code = requestErrorStatus(error);
      if (code === 409) {
        if (checkingPending) {
          // A recovery review may be stale or the original permit may
          // still be live. Neither case settles the underlying save.
          setResolution(undefined);
          setRecoveryConflict(true);
          return;
        }
        setResult(undefined);
        setConflict(true);
        onPendingChange(undefined);
      }
      if (code === 401 || code === 403 || code === 404) clear();
      // Receipts are credential-specific. Recheck the authorized list of
      // interrupted saves before assuming a missing receipt means no claim.
      if (checkingPending && code === 404) onMissingSave();
    } finally {
      if (!next.signal.aborted) setBusy(false);
    }
  }
  function load(fileId: string) {
    void run(async (signal) => {
      const { data } = await open.savePrivate({ stackId, data: { fileId }, params: { signal } });
      if (signal.aborted) return;
      setResult(undefined);
      if (!opened) setConflict(false);
      setOpened(opened ? { ...opened, current: data } : { fileId, file: data, draft: data.contents });
    });
  }
  function saved(value: HostSaveView) {
    onPendingChange(
      ['Prepared', 'Replacing', 'Unknown', 'Conflict'].includes(value.status) ? value.operationId : undefined,
    );
    setResolution(undefined);
    setResult(value);
    if (value.status === 'Rejected') setConflict(true);
    if (value.status === 'Saved' || value.status === 'Resolved') {
      if (value.status === 'Saved') setOpened(undefined);
      else setConflict(true);
      void client.invalidateQueries({ queryKey: ['getStack', { stackId }] });
    }
  }
  function submit() {
    if (!opened) return;
    const { fileId, file, draft } = opened;
    const operationId = result?.reviewId ? result.operationId : crypto.randomUUID();
    void run(async (signal) => {
      if (result?.reviewId) onPendingChange(operationId);
      const { data } = await save.savePrivate({
        stackId,
        data: {
          fileId,
          operationId,
          reviewId: result?.reviewId,
          guard: file.guard,
          rowVersion: file.rowVersion,
          contents: draft,
        },
        params: { signal },
      });
      if (!signal.aborted) saved(data);
    });
  }
  const pending = pendingSave;
  const recovery = resolution?.operationId === pending ? resolution : undefined;
  return (
    <section aria-label="Private Compose documents" className="min-w-0 space-y-3">
      {!opened && (
        <div className="flex flex-wrap gap-2">
          {documents.map(({ fileId: id, path }) => (
            <Button
              key={id}
              type="button"
              disabled={busy || !!pending}
              variant="outline"
              className="h-auto whitespace-normal break-all"
              onClick={() => load(id)}>
              Open {path}
            </Button>
          ))}
        </div>
      )}
      {result?.status === 'Saved' && <p role="status">Saved on the host. Review changes to compare the new version.</p>}
      {result?.status === 'Rejected' && (
        <p role="alert">Save rejected before writing. Compare with disk before reviewing another save.</p>
      )}
      {result?.status === 'Resolved' && (
        <p role="status">
          Recovery acknowledged.{' '}
          {opened ? 'Compare your draft with disk before saving again.' : 'Recovery made no changes to host files.'}
        </p>
      )}
      {opened && (
        <>
          <AlertMessage type="warning" title="Private Compose document">
            Files can contain credentials. An external watcher may deploy a saved change even when Citadel deployments
            are off.
          </AlertMessage>
          {opened.current || result?.reviewId ? (
            <MonacoDiff
              title="Compare draft with disk"
              format="text"
              language="yaml"
              original={(opened.current ?? opened.file).contents}
              modified={opened.draft}
            />
          ) : (
            <MonacoEditor
              key={opened.file.guard}
              language="yaml"
              minHeight={280}
              value={opened.draft}
              readOnly={busy || !opened.file.writable || !!pending}
              onValueChange={(text) => {
                const crlf =
                  opened.file.contents.includes('\r\n') && !opened.file.contents.replaceAll('\r\n', '').includes('\n');
                setOpened({ ...opened, draft: crlf ? text.replace(/\r?\n/g, '\r\n') : text });
                setResult(undefined);
              }}
            />
          )}
          {opened.file.original != null && (
            <details>
              <summary>Compare linked and current YAML</summary>
              <MonacoDiff
                format="text"
                language="yaml"
                original={opened.file.original}
                modified={opened.file.contents}
              />
            </details>
          )}
          {!opened.file.writable && (
            <p>Saving requires a dedicated writable mapping, file ownership and a private recovery directory.</p>
          )}
          {conflict && !result && (
            <p role="alert">This review expired or the file changed. Your draft is still here.</p>
          )}
          {result?.reviewId && <p className="break-all">Changed inputs · {result.changedFiles.join(', ')}</p>}
          <div className="flex flex-wrap gap-2">
            {pending ? null : opened.current ? (
              <>
                <Button
                  type="button"
                  onClick={() => {
                    setOpened({ ...opened, file: opened.current!, current: undefined });
                    setConflict(false);
                  }}>
                  Keep draft and review again
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => {
                    setOpened({
                      ...opened,
                      file: opened.current!,
                      draft: opened.current!.contents,
                      current: undefined,
                    });
                    setConflict(false);
                  }}>
                  Discard draft and reload
                </Button>
              </>
            ) : (
              <>
                {opened.file.writable && (
                  <Button
                    type="button"
                    disabled={busy || conflict || opened.draft === opened.file.contents}
                    onClick={submit}>
                    {result?.reviewId ? 'Confirm save' : 'Review save'}
                  </Button>
                )}
                {result?.reviewId && (
                  <Button type="button" variant="outline" disabled={busy} onClick={() => setResult(undefined)}>
                    Edit draft
                  </Button>
                )}
                <Button type="button" variant="outline" disabled={busy} onClick={() => load(opened.fileId)}>
                  Compare with disk
                </Button>
              </>
            )}
            <Button type="button" variant="outline" onClick={clear}>
              Close and clear
            </Button>
          </div>
        </>
      )}
      {pending && (
        <Button
          type="button"
          disabled={busy}
          onClick={() =>
            void run(async (signal) => {
              const { data } = await status.savePrivate({ stackId, operationId: pending, params: { signal } });
              if (!signal.aborted) saved(data);
            }, true)
          }>
          Check save status
        </Button>
      )}
      {pending && (
        <Button
          type="button"
          variant="outline"
          disabled={busy}
          onClick={() =>
            void run(async (signal) => {
              const { data } = await resolve.savePrivate({
                stackId,
                operationId: pending,
                data: { reviewId: recovery?.reviewId },
                params: { signal },
              });
              if (signal.aborted) return;
              if (data.status === 'Resolved') saved(data);
              else setResolution(data);
            }, true)
          }>
          {recovery?.reviewId ? 'Accept current disk without writing' : 'Review save conflict'}
        </Button>
      )}
      {recoveryConflict && (
        <p role="alert">Recovery is not ready or the file changed. Check the save and review again.</p>
      )}
      {recovery?.reviewId && (
        <p role="alert">
          {recovery.changedFiles.length
            ? recovery.changedFiles.join(', ') + '.'
            : 'The saved document is missing or no longer selected.'}{' '}
          This leaves host files and recovery copies untouched. Compare your draft again before any further save.
        </p>
      )}
      {pending && (
        <p role="status" className="break-all">
          Save {pending} ·{' '}
          {result?.status === 'Review' ? 'Awaiting acknowledgement' : (result?.status ?? 'Pending recovery')}. Check the
          outcome before making another change.
        </p>
      )}
    </section>
  );
}
