import { useState } from 'react';
import { act, renderHook, screen } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import { useConfigurationCopyReview } from './use-configuration-copy-review';

function Form({ save }: { save: (value: string) => void }) {
  const [name, setName] = useState('Initial draft');
  const { confirmSave, review } = useConfigurationCopyReview<string>({
    title: 'Review stack copy',
    sourceName: 'Production',
    describe: (name) => ({ name, warning: 'Volumes can reuse existing data.' }),
  });
  return (
    <>
      <input aria-label="Name" value={name} onChange={(e) => setName(e.target.value)} />
      <button
        onClick={async () => {
          if (await confirmSave(name)) save(name);
        }}>
        Review &amp; create
      </button>
      {review}
    </>
  );
}

describe('configuration copy review', () => {
  it('reviews the final edited value and saves only after confirmation', async () => {
    const save = vi.fn();
    const { user } = renderCitadel(<Form save={save} />);
    await user.clear(screen.getByRole('textbox', { name: 'Name' }));
    await user.type(screen.getByRole('textbox', { name: 'Name' }), 'Staging');
    await user.click(screen.getByRole('button', { name: 'Review & create' }));
    const dialog = screen.getByRole('dialog', { name: 'Review stack copy' });
    expect(dialog).toHaveAccessibleDescription('Create Staging from Production.');
    expect(dialog).toHaveTextContent('The copy won’t run until you deploy it.');
    expect(dialog).toHaveTextContent('Shared resources');
    expect(dialog).toHaveTextContent('Volumes can reuse existing data.');
    expect(dialog).toHaveTextContent('Excludes volume data');
    expect(save).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Create copy' }));
    expect(save).toHaveBeenCalledExactlyOnceWith('Staging');
  });

  it('dismisses without creating and requires review again after editing', async () => {
    const save = vi.fn();
    const { user } = renderCitadel(<Form save={save} />);
    await user.click(screen.getByRole('button', { name: 'Review & create' }));
    await user.keyboard('{Escape}');
    expect(save).not.toHaveBeenCalled();
    await user.clear(screen.getByRole('textbox', { name: 'Name' }));
    await user.type(screen.getByRole('textbox', { name: 'Name' }), 'Second draft');
    await user.click(screen.getByRole('button', { name: 'Review & create' }));
    expect(screen.getByRole('dialog')).toHaveTextContent('Create Second draft from Production.');
    await user.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(save).not.toHaveBeenCalled();
  });

  it('settles a pending confirmation as cancelled when the form unmounts', async () => {
    const { result, unmount } = renderHook(() =>
      useConfigurationCopyReview<string>({
        title: 'Review stack copy',
        sourceName: 'Production',
        describe: (name) => ({ name, warning: 'Volumes can reuse existing data.' }),
      }),
    );
    let pending!: Promise<boolean>;
    act(() => {
      pending = result.current.confirmSave('Draft');
    });
    unmount();
    await expect(pending).resolves.toBe(false);
  });
});
