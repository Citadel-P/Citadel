import { useEffect, useRef, useState } from 'react';
import { toast } from 'sonner';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { useApiClientContext } from '@/api/api-client-context';
import { invokeResource } from '@/api/dispatch';
import { downloadText } from '@/components/custom/workload-file-editor';
import { defaultNodes, nodeTitle } from './nodes';
import { operationId, stepStatus } from './steps';

// Fetch saved output only on request, one authorized child at a time.
// Keep the assembled text out of the query cache and browser storage.
export function useRunDownload(run: WorkflowRunView) {
  const { apiClient } = useApiClientContext();
  const controller = useRef<AbortController | null>(null);
  const [pending, setPending] = useState(false);
  useEffect(() => () => controller.current?.abort(), []);
  async function download() {
    if (controller.current || run.status === 'Running') return;
    controller.current = new AbortController();
    const { signal } = controller.current;
    setPending(true);
    try {
      const blocks: string[] = [];
      for (const [index, node] of (run.definition?.nodes ?? defaultNodes).entries()) {
        signal.throwIfAborted();
        const step = run.steps?.[index];
        const id = operationId(run, node, index);
        const lines = [`=== ${index + 1}. ${nodeTitle(node)} · ${stepStatus(run, node, index)} ===`];
        if (node.kind === 'ContainerAction')
          lines.push('Platform ID ' + node.platformId, 'Container ID ' + node.containerId);
        if (node.kind === 'DeploymentAction') lines.push('Deployment ID ' + node.deploymentId);
        if (node.kind === 'StackAction') lines.push('Stack ID ' + node.stackId);
        if (step?.startedAt) lines.push('Started ' + step.startedAt);
        if (step?.finishedAt) lines.push('Finished ' + step.finishedAt);
        if (step?.output) lines.push('Result ' + JSON.stringify(step.output));
        if (step?.errorCode) lines.push('Error code ' + step.errorCode);
        if (step?.reason) lines.push(step.reason);
        if (id && node.kind === 'Build') {
          const { data } = await invokeResource(apiClient, 'getBuildRunLogs', { id }, { signal });
          if (data.runId !== id) throw new Error();
          for (const entry of data.logs) lines.push(entry.createdAt + ' [' + entry.stream + '] ' + entry.message);
        } else if (id && (node.kind === 'Backup' || node.kind === 'Script')) {
          const { data } =
            node.kind === 'Backup'
              ? await invokeResource(apiClient, 'getBackupRunLogs', { id }, { signal })
              : await invokeResource(apiClient, 'getScriptRunLogs', { id: node.scriptId, runId: id }, { signal });
          if (data.runId !== id) throw new Error();
          lines.push(data.logs || 'No saved output.');
        } else if (id) {
          const { data } = await invokeResource(
            apiClient,
            'getOperationLogs',
            { id, query: { all: true } },
            { signal },
          );
          if (data.id !== id || data.hasMore) throw new Error();
          if (data.expired) lines.push('Saved logs expired.');
          else for (const entry of data.entries) lines.push(entry.createdAt + ' ' + entry.message);
        }
        blocks.push(lines.join('\n'));
      }
      if (!signal.aborted) downloadText('workflow-' + run.id + '.log', blocks.join('\n\n'));
    } catch {
      if (!signal.aborted) toast.error('Could not download all step logs. Check the individual steps and try again.');
    } finally {
      controller.current = null;
      if (!signal.aborted) setPending(false);
    }
  }
  return { download, pending };
}
