import { renderCitadel } from '@/test/render-citadel';
import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { Rocket } from 'lucide-react';
import { ActionWithDialog } from './action-with-dialog';

describe('ActionWithDialog', () => {
  it('keeps the standard triggered confirmation flow working', async () => {
    const user = userEvent.setup();
    const onConfirm = vi.fn();
    renderCitadel(<ActionWithDialog name="nginx" title="Deploy" icon={<Rocket />} onClick={onConfirm} />);

    await user.click(screen.getByRole('button', { name: 'Deploy' }));

    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByRole('heading', { name: 'Confirm Deploy' })).toBeInTheDocument();
    const confirmButton = within(dialog).getByRole('button', { name: 'Deploy' });
    expect(confirmButton).toBeDisabled();

    await user.type(within(dialog).getByRole('textbox', { name: 'Enter nginx to confirm' }), 'nginx');
    await user.click(confirmButton);

    await waitFor(() => expect(onConfirm).toHaveBeenCalledOnce());
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('pulses three times only on a new hint and respects reduced motion', () => {
    const cancel = vi.fn();
    const animate = vi.fn(() => ({ cancel }));
    const previous = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'animate');
    Object.defineProperty(HTMLElement.prototype, 'animate', { value: animate, configurable: true });
    const action = (pendingHint?: string) => (
      <ActionWithDialog name="nginx" title="Redeploy" icon={<Rocket />} pendingHint={pendingHint} />
    );
    try {
      const { rerender } = renderCitadel(action('Pending'));
      expect(animate).not.toHaveBeenCalled();
      rerender(action());
      rerender(action('Pending'));
      rerender(action('Pending'));
      expect(animate).toHaveBeenCalledExactlyOnceWith(expect.any(Array), expect.objectContaining({ iterations: 3 }));
      rerender(action());
      expect(cancel).toHaveBeenCalledOnce();
      vi.mocked(window.matchMedia).mockReturnValueOnce({ matches: true } as MediaQueryList);
      rerender(action('Pending'));
      expect(animate).toHaveBeenCalledOnce();
    } finally {
      if (previous) Object.defineProperty(HTMLElement.prototype, 'animate', previous);
      else Reflect.deleteProperty(HTMLElement.prototype, 'animate');
    }
  });

  it('outlines a destructive trigger and keeps its confirmation solid', async () => {
    const { user } = renderCitadel(
      <ActionWithDialog name="nginx" title="Delete" icon={<Rocket />} variant="destructive" onClick={vi.fn()} />,
    );
    const trigger = screen.getByRole('button', { name: 'Delete' });
    expect(trigger).toHaveAttribute('data-variant', 'destructive-outline');

    await user.click(trigger);

    const confirm = within(screen.getByRole('dialog')).getByRole('button', { name: 'Delete' });
    expect(confirm).toHaveAttribute('data-variant', 'destructive');
  });
});
