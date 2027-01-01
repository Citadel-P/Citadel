import type { Monaco } from '@monaco-editor/react';
import { act, renderHook, waitFor } from '@testing-library/react';
import { useScriptEditor } from './script';

it('updates the Script argument declaration without leaking inputs into the next editor', async () => {
  const libraries = new Map<string, string>();
  const defaults = {
    getCompilerOptions: () => ({}),
    setCompilerOptions: vi.fn(),
    addExtraLib(source: string, uri: string) {
      libraries.set(uri, source);
      return { dispose: () => libraries.delete(uri) };
    },
  };
  const monaco = {
    languages: {
      typescript: {
        ScriptTarget: {},
        ModuleKind: {},
        ModuleResolutionKind: {},
        typescriptDefaults: defaults,
        javascriptDefaults: defaults,
      },
    },
  } as unknown as Monaco;
  const { result, rerender, unmount } = renderHook(useScriptEditor, {
    initialProps: [{ name: 'tag', type: 'string' }],
  });
  act(() => result.current(monaco));
  const inputs = () => libraries.get('file:///citadel/script/inputs.d.ts');
  await waitFor(() =>
    expect(libraries.get('file:///citadel/script/globals.d.ts')).toContain('const args: CitadelScriptInputs'),
  );
  expect(inputs()).toContain('"tag": string;');
  rerender([
    { name: 'tag', type: 'number' },
    { name: 'unknown', type: '' },
  ]);
  expect(inputs()).toContain('"tag": number;');
  expect(inputs()).not.toContain('unknown');
  rerender([]);
  expect(inputs()).toBeUndefined();
  rerender([
    { name: 'ready', type: 'boolean' },
    { name: 'tags', type: 'string[]' },
  ]);
  expect(inputs()).toContain('"tags": string[];');
  expect(inputs()).toContain('"ready": boolean;');
  expect(inputs()).not.toContain('"tag":');
  unmount();
  expect(inputs()).toBeUndefined();
});
