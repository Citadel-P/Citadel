import { fireEvent, render, screen, within } from '@testing-library/react';
import { MonacoDiff } from './editors';

const diff = vi.hoisted(() => vi.fn((_props: unknown) => null));
vi.mock('@monaco-editor/react', () => ({ DiffEditor: diff }));
vi.mock('monaco-editor', () => ({}));
vi.mock('@/lib/appearance/appearance-context', () => ({ useAppearance: () => ({ effectiveMode: 'light' }) }));

it.each([
  ['yaml', '  image: nginx', '    image: nginx'],
  ['key_value', 'VALUE=a', 'VALUE=a '],
] as const)('compares whitespace in %s files', (language, original, modified) => {
  render(<MonacoDiff original={original} modified={modified} language={language} format="text" />);
  expect(diff.mock.lastCall?.[0]).toMatchObject({
    original,
    modified,
    options: { readOnly: true, ignoreTrimWhitespace: false },
  });
});

it('keeps object keys in the same order on both sides of activity diffs', () => {
  render(
    <MonacoDiff original={{ tag: 'old', name: 'app' }} modified={{ name: 'app', tag: 'new' }} format="yaml" sortKeys />,
  );
  expect(diff.mock.lastCall?.[0]).toMatchObject({
    original: 'name: app\ntag: old\n',
    modified: 'name: app\ntag: new\n',
  });
});

it('moves the accessible layout selector into a supplied toolbar and preserves the preference', () => {
  function Toolbar({ children }: { children: React.ReactNode }) {
    return (
      <div role="group" aria-label="Actions">
        {children}
      </div>
    );
  }
  const props = { original: 'one', modified: 'two', format: 'text' } as const;
  const { unmount } = render(<MonacoDiff {...props} layoutSlot={Toolbar} />);
  const actions = screen.getByRole('group', { name: 'Actions' });
  expect(screen.getByRole('radiogroup', { name: 'Diff layout' })).toBeVisible();
  fireEvent.click(within(actions).getByRole('radio', { name: 'Inline diff' }));
  expect(diff.mock.lastCall?.[0]).toMatchObject({ options: { renderSideBySide: false } });
  unmount();
  render(<MonacoDiff {...props} />);
  expect(screen.getByRole('radio', { name: 'Inline diff', checked: true })).toBeVisible();
  fireEvent.click(screen.getByRole('radio', { name: 'Side-by-side diff' }));
  expect(diff.mock.lastCall?.[0]).toMatchObject({
    options: { renderSideBySide: true, useInlineViewWhenSpaceIsLimited: false },
  });
});
