import { act, screen, waitFor } from '@testing-library/react';
import { toast } from 'sonner';
import { AppearanceProvider } from '@/lib/appearance/appearance-provider';
import { renderCitadel } from '@/test/render-citadel';
import { Sheet, SheetContent, SheetDescription, SheetTitle } from './sheet';
import { Toaster } from './sonner';

afterEach(() => {
  act(() => toast.dismiss());
});

it('keeps countdowns attached to timed notifications across stacking and loading updates', async () => {
  renderCitadel(
    <AppearanceProvider>
      <Toaster />
    </AppearanceProvider>,
  );
  act(() => {
    toast.info('Waiting for input', { duration: Infinity });
    toast.loading('Starting container', { id: 'start' });
    toast.warning('Check configuration', { duration: 8500 });
  });
  const warning = (await screen.findByText('Check configuration')).closest<HTMLElement>('[data-sonner-toast]')!;
  const loading = screen.getByText('Starting container').closest('[data-sonner-toast]');
  const persistent = screen.getByText('Waiting for input').closest('[data-sonner-toast]');
  await waitFor(() => expect(warning).toHaveAttribute('data-countdown'));
  expect(warning.style.getPropertyValue('--toast-lifetime')).toBe('8500ms');
  expect(loading).not.toHaveAttribute('data-countdown');
  expect(persistent).not.toHaveAttribute('data-countdown');

  act(() => {
    toast.success('Container started', { id: 'start' });
  });
  await waitFor(() => expect(loading).toHaveAttribute('data-countdown'));
  expect(loading).toHaveStyle('--toast-lifetime: 4000ms');
  expect(persistent).not.toHaveAttribute('data-countdown');
  expect(warning.style.getPropertyValue('--toast-lifetime')).toBe('8500ms');
});

it('starts the next countdown while a dismissed toast is still leaving', async () => {
  renderCitadel(
    <AppearanceProvider>
      <Toaster />
    </AppearanceProvider>,
  );
  act(() => {
    toast.loading('Preparing', { id: 'preparing' });
  });
  await screen.findByText('Preparing');
  act(() => {
    toast.dismiss('preparing');
    requestAnimationFrame(() => toast.success('Ready'));
  });
  const ready = await screen.findByText('Ready');
  await waitFor(() => expect(ready.closest('[data-sonner-toast]')).toHaveAttribute('data-countdown'));
});

it('dismisses the notification independently of the sheet and keeps backdrop dismissal working', async () => {
  const { user } = renderCitadel(
    <AppearanceProvider>
      <Sheet defaultOpen>
        <SheetContent side="bottom">
          <SheetTitle>Backup run</SheetTitle>
          <SheetDescription>Manual backup</SheetDescription>
        </SheetContent>
      </Sheet>
      <Toaster />
    </AppearanceProvider>,
  );
  const sheet = await screen.findByRole('dialog', { name: 'Backup run' });
  act(() => {
    toast.success('Backup run finished', { duration: Infinity });
  });
  const dismiss = await screen.findByLabelText('Dismiss notification');
  await user.click(dismiss);
  await waitFor(() => expect(dismiss).not.toBeInTheDocument());
  expect(sheet).toBeVisible();

  await user.click(document.querySelector<HTMLElement>('[data-slot="sheet-overlay"]')!);
  await waitFor(() => expect(sheet).not.toBeInTheDocument());
});
