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
    showPolicyFindingsToast('warning', 'Deployment started with 1 policy finding.', <li>Use a private cgroup.</li>, id);
  });
}

it('closes a policy findings toast from its close button', async () => {
  const user = userEvent.setup();
  render(<Toaster />);
  showAfterProgress('action-close');
  expect(await screen.findByText('Deployment started with 1 policy finding.')).toBeVisible();
  await user.click(screen.getByRole('button', { name: /close toast/i }));
  await waitFor(() => expect(screen.queryByText('Deployment started with 1 policy finding.')).toBeNull());
});

it('preserves the countdown when toggling policy findings', async () => {
  const user = userEvent.setup();
  render(<Toaster />);
  showAfterProgress('action-expanded');
  const details = await screen.findByRole('button', { name: 'View details' });
  const toastItem = details.closest('[data-sonner-toast]')!;
  const countdown = toastItem.querySelector('.citadel-toast-countdown');
  expect(countdown).toBeInTheDocument();

  await user.click(details);
  expect(await screen.findByText('Use a private cgroup.')).toBeVisible();
  expect(toastItem.querySelector('.citadel-toast-countdown')).toBe(countdown);
  await user.click(screen.getByRole('button', { name: 'Hide details' }));
  await waitFor(() => expect(screen.queryByText('Use a private cgroup.')).toBeNull());
  expect(toastItem.querySelector('.citadel-toast-countdown')).toBe(countdown);
});
