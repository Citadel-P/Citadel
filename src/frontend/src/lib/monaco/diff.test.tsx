import { render } from '@testing-library/react';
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
