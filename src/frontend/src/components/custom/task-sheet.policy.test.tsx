import { screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { toast } from 'sonner';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { TaskSheet } from './task-sheet';

vi.mock('@/lib/atoms', () => ({
  useTaskSheet: () => ({
    state: {
      open: true,
      task: { kind: 'swarmService', payload: { id: 'api', name: 'API', action: 'scale', replicas: 3 } },
    },
    close: vi.fn(),
  }),
}));
vi.mock('@/lib/monaco', () => ({ MonacoDiff: () => null, MonacoEditor: () => null }));
vi.mock('@/components/custom/log-viewer', () => ({
  LogViewer: ({ logs }: { logs: { message: string }[] }) => (
    <ul>
      {logs.map((line, i) => (
        <li key={i}>{line.message}</li>
      ))}
    </ul>
  ),
}));

const accepted = 'Scale accepted with 1 policy violation. Rollout in progress.';
const failed = 'Service rollout failed.';
const violation = 'Set the memory ceiling on the service.';

it.each([
  { terminal: { stage: 'Accepted', message: accepted, isCompleted: true, isWarning: true }, expected: accepted },
  { terminal: { stage: 'Failed', errorMessage: failed }, expected: failed },
  { terminal: null, expected: /stream ended before Citadel confirmed/i },
])('shows the reported outcome and keeps earlier policy evidence ($expected)', async ({ terminal, expected }) => {
  const success = vi.spyOn(toast, 'success').mockClear();
  const warning = vi.spyOn(toast, 'warning').mockClear();
  server.use(
    http.post('*/api/v1/swarmServices/api/scale', () =>
      HttpResponse.json([
        { stage: 'PolicyFinding', message: violation, isWarning: true },
        ...(terminal ? [terminal] : []),
      ]),
    ),
  );
  renderCitadel(<TaskSheet type="SwarmService" />);
  expect(await screen.findByText(expected)).toBeVisible();
  expect(screen.getByText(violation)).toBeVisible();
  if (terminal?.stage === 'Accepted') await waitFor(() => expect(warning).toHaveBeenCalledWith(accepted));
  else expect(warning).not.toHaveBeenCalled();
  expect(success).not.toHaveBeenCalled();
});
