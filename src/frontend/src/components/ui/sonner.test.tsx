import { act, screen, waitFor } from '@testing-library/react';
import { toast } from 'sonner';
import { AppearanceProvider } from '@/lib/appearance/appearance-provider';
import { renderCitadel } from '@/test/render-citadel';
import { Sheet, SheetContent, SheetDescription, SheetTitle } from './sheet';
import { Toaster } from './sonner';

afterEach(() => {
  act(() => toast.dismiss());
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
