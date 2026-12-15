import { useConfirmByName } from '@/lib/hooks';
import { renderCitadel } from '@/test/render-citadel';
import { act, renderHook, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { Rocket } from 'lucide-react';
import { ActionWithDialog } from './action-with-dialog';

describe('ActionWithDialog', () => {
  it('blocks another confirmation as soon as the dialog starts closing', () => {
    const onConfirm = vi.fn();
    const { result, rerender } = renderHook((open) => useConfirmByName({ name: 'nginx', open, onConfirm }), {
      initialProps: true,
    });
    act(() => result.current.setInput('nginx'));
    expect(result.current.isConfirmDisabled).toBe(false);

    rerender(false);
    expect(result.current.isConfirmDisabled).toBe(true);
    act(() => result.current.handleConfirm());
    expect(onConfirm).not.toHaveBeenCalled();
  });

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

  it('keeps the motion-safe glow on while pending changes can be applied, including on initial load', () => {
    const action = { name: 'nginx', title: 'Redeploy', icon: <Rocket />, pendingHint: 'Pending' };
    const button = () => screen.getByRole('button', { name: 'Redeploy' });
    const glow = 'motion-safe:animate-pending-action';
    const { rerender } = renderCitadel(<ActionWithDialog {...action} />);
    expect(button()).toHaveClass(glow);

    rerender(<ActionWithDialog {...action} loading />);
    expect(button()).not.toHaveClass(glow);
    rerender(<ActionWithDialog {...action} disabled />);
    expect(button()).not.toHaveClass(glow);
    rerender(<ActionWithDialog {...action} />);
    expect(button()).toHaveClass(glow);
    rerender(<ActionWithDialog {...action} pendingHint={undefined} />);
    expect(button()).not.toHaveClass(glow);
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
