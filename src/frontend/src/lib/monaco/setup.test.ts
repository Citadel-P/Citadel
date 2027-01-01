import type { MonacoYamlOptions } from 'monaco-yaml';
import { initializeMonaco, registerYamlSchema } from './setup';

const mocks = vi.hoisted(() => ({
  init: vi.fn(async () => ({})),
  config: vi.fn(),
  update: vi.fn(),
  configureYaml: vi.fn((_: unknown, options: MonacoYamlOptions) => ({
    getOptions: () => options,
    update: (next: MonacoYamlOptions) => {
      mocks.update(next);
      Object.assign(options, next);
    },
  })),
  yaml: vi.fn(),
  keyValue: vi.fn(),
  stringList: vi.fn(),
}));
vi.mock('@monaco-editor/react', () => ({ loader: { init: mocks.init, config: mocks.config } }));
vi.mock('monaco-editor', () => ({ editor: { createWebWorker: vi.fn() } }));
vi.mock('monaco-yaml', () => ({ configureMonacoYaml: mocks.configureYaml }));
vi.mock('./yaml', () => ({ registerYaml: mocks.yaml }));
vi.mock('./key_value', () => ({ registerKeyValue: mocks.keyValue }));
vi.mock('./string_list', () => ({ registerStringList: mocks.stringList }));

it('shares setup across simultaneous editors and registers each language once', async () => {
  const first = initializeMonaco();
  const second = initializeMonaco();
  expect(second).toBe(first);
  await first;
  await initializeMonaco();
  expect(mocks.config).toHaveBeenCalledOnce();
  expect(mocks.init).toHaveBeenCalledOnce();
  expect(mocks.yaml).toHaveBeenCalledOnce();
  expect(mocks.keyValue).toHaveBeenCalledOnce();
  expect(mocks.stringList).toHaveBeenCalledOnce();

  const schema = { uri: 'inmemory://schema/test.json', fileMatch: ['file:///test.yaml'], schema: { type: 'object' } };
  registerYamlSchema(schema);
  registerYamlSchema(schema);
  expect(mocks.configureYaml).toHaveBeenCalledWith(
    expect.anything(),
    expect.objectContaining({ enableSchemaRequest: false }),
  );
  expect(mocks.update).toHaveBeenCalledOnce();
  expect(mocks.update).toHaveBeenCalledWith({
    schemas: [
      expect.objectContaining({ uri: 'inmemory://schema/compose-spec.json' }),
      expect.objectContaining({ uri: 'inmemory://schema/docker-stack-compose-v3.13.json' }),
      schema,
    ],
  });
});
