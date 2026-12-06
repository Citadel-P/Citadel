import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { Toaster, toast } from 'sonner';
import { showPolicyFindingsToast } from './policy-action-feedback';

afterEach(() => {
  act(() => toast.dismiss());
});

function showAfterProgress(id: string) {
  act(() => {
    toast.loading('Start in progress', { id, description: 'nginx' });
  });
  act(() => {
    showPolicyFindingsToast(
      'warning',
      'Deployment started with 1 policy violation.',
      <li>Use a private cgroup.</li>,
      id,
    );
  });
}

it('closes a policy findings toast from its close button', async () => {
  const user = userEvent.setup();
  render(<Toaster />);
  showAfterProgress('action-close');
  expect(await screen.findByText('Deployment started with 1 policy violation.')).toBeVisible();
  await user.click(screen.getByRole('button', { name: /close toast/i }));
  await waitFor(() => expect(screen.queryByText('Deployment started with 1 policy violation.')).toBeNull());
});

it('dismisses a collapsed policy findings toast on its own but keeps it while details are open', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    render(<Toaster />);
    showAfterProgress('action-expanded');
    await user.click(await screen.findByRole('button', { name: 'View details' }));
    expect(screen.getByText('Use a private cgroup.')).toBeVisible();
    await user.unhover(screen.getByText('Use a private cgroup.'));
    act(() => vi.advanceTimersByTime(30_000));
    expect(screen.getByText('Deployment started with 1 policy violation.')).toBeVisible();

    await user.click(screen.getByRole('button', { name: 'Hide details' }));
    await user.unhover(screen.getByText('Deployment started with 1 policy violation.'));
    act(() => vi.advanceTimersByTime(11_000));
    await waitFor(() => expect(screen.queryByText('Deployment started with 1 policy violation.')).toBeNull());
  } finally {
    vi.useRealTimers();
  }
});
