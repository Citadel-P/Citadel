import { screen, waitFor } from '@testing-library/react';
import { delay, http, HttpResponse } from 'msw';
import { Toaster, toast } from 'sonner';
import { useActionMutation, useHTTPErrorHandler } from '@/lib/hooks';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';

function Probe() {
  useHTTPErrorHandler();
  const { mutateAsync } = useActionMutation('startDeployments', { title: 'Start', resources: { name: 'redis' } });
  return <button onClick={() => void mutateAsync({ data: ['d1'] }).catch(() => {})}>Run</button>;
}

const respond = (body: () => Response, wait: number) =>
  server.use(
    http.post('*/api/v1/deployments/start', async () => {
      await delay(wait);
      return body();
    }),
  );

const spies = () => ({
  loading: vi.spyOn(toast, 'loading').mockClear(),
  dismiss: vi.spyOn(toast, 'dismiss').mockClear(),
  error: vi.spyOn(toast, 'error').mockClear(),
});

it('reports a failure once, by name, while the global error toast is active', async () => {
  const { loading, error } = spies();
  respond(() => HttpResponse.json({ status: 409, detail: 'Already applying.' }, { status: 409 }), 700);
  const { user } = renderCitadel(<Probe />);
  await user.click(screen.getByRole('button', { name: 'Run' }));
  await waitFor(() => expect(error).toHaveBeenCalled(), { timeout: 5000 });
  const { id } = loading.mock.calls[0][1] as { id: string };
  expect(error).toHaveBeenCalledOnce();
  expect(error).toHaveBeenCalledWith('Start failed for redis', { id, description: 'Already applying.' });
});

it('clears the progress toast after a slow success and shows none for a fast one', async () => {
  const { loading, dismiss, error } = spies();
  respond(() => new HttpResponse(null, { status: 204 }), 700);
  const { user } = renderCitadel(<Probe />);
  await user.click(screen.getByRole('button', { name: 'Run' }));
  await waitFor(() => expect(dismiss).toHaveBeenCalledOnce(), { timeout: 5000 });
  expect(loading).toHaveBeenCalledWith('Start in progress', expect.objectContaining({ description: 'redis' }));
  expect(dismiss).toHaveBeenCalledWith((loading.mock.calls[0][1] as { id: string }).id);

  loading.mockClear();
  dismiss.mockClear();
  respond(() => new HttpResponse(null, { status: 204 }), 0);
  await user.click(screen.getByRole('button', { name: 'Run' }));
  await waitFor(() => expect(dismiss).toHaveBeenCalledOnce());
  await new Promise((resolve) => setTimeout(resolve, 600));
  expect(loading).not.toHaveBeenCalled();
  expect(error).not.toHaveBeenCalled();
});

it('replaces progress with one warning containing each remediation after a confirmed start', async () => {
  const { loading, error } = spies();
  const warning = vi.spyOn(toast, 'warning').mockClear();
  const remedies = ['Use --cgroupns=private.', 'Use --security-opt=no-new-privileges.'];
  respond(
    () =>
      HttpResponse.json({
        operationId: 'op',
        policyFindings: [
          { resourceId: 'd1', violations: remedies.map((message) => ({ message, affectedMembers: 1 })) },
        ],
      }),
    700,
  );
  const { user } = renderCitadel(
    <>
      <Probe />
      <Toaster />
    </>,
  );
  await user.click(screen.getByRole('button', { name: 'Run' }));
  const toggle = await screen.findByRole('button', { name: 'View details' });
  const title = 'Deployment started with 2 policy violations.';
  const id = loading.mock.calls[0][1]?.id;
  expect(warning).toHaveBeenCalledOnce();
  expect(warning).toHaveBeenCalledWith(title, expect.objectContaining({ id }));
  expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await user.click(toggle);
  for (const remedy of remedies) expect(await screen.findByText(remedy)).toBeVisible();
  expect(toggle).toHaveAttribute('aria-expanded', 'true');
  expect(toggle).toHaveFocus();
  expect(warning).toHaveBeenLastCalledWith(title, expect.objectContaining({ id }));
  expect(screen.getAllByText(title)).toHaveLength(1);
  await user.keyboard('{Enter}');
  await waitFor(() => expect(toggle).toHaveAttribute('aria-expanded', 'false'));
  for (const remedy of remedies) expect(screen.queryByText(remedy)).not.toBeInTheDocument();
  expect(error).not.toHaveBeenCalled();
});
