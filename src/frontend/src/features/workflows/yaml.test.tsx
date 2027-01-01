import { renderCitadel as render } from '@/test/render-citadel';
import { fireEvent, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState, type ComponentProps } from 'react';
import type { MonacoEditor } from '@/lib/monaco';
import { registry, maxDelay, maxSteps, maxParallelism } from './nodes';
import { workflowYamlSchema } from './yaml-schema';
import { yamlDocument } from './yaml-definition';
import { WorkflowYaml } from './yaml';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({ value, onValueChange }: ComponentProps<typeof MonacoEditor>) => (
    <textarea aria-label="YAML" value={value} onChange={(event) => onValueChange?.(event.target.value)} />
  ),
}));

const catalog = {
  scripts: [{ value: 'check', label: 'Verify' }],
  gitRepositories: [],
  builds: [],
  deployments: [],
  policies: [],
  rules: [],
  stacks: [],
  platforms: [],
  containers: [],
  actionDeployments: [],
  actionStacks: [],
};
const definition = { id: 'workflow-id', version: 7, name: 'Initial', nodes: [] };
const valid = 'name: Edited\nsteps:\n  - script: Verify\n';

function Editor({ onApply, onChange }: Pick<ComponentProps<typeof WorkflowYaml>, 'onApply' | 'onChange'>) {
  const [edits, setEdits] = useState<string>();
  return (
    <WorkflowYaml
      document={yamlDocument(definition, catalog, edits)}
      onChange={(source) => {
        setEdits(source);
        onChange(source);
      }}
      onApply={onApply}
    />
  );
}

it('keeps invalid edits separate and applies a valid document against the current revision', async () => {
  const onChange = vi.fn();
  const onApply = vi.fn();
  const user = userEvent.setup();
  render(<Editor onChange={onChange} onApply={onApply} />);
  const source = screen.getByRole('textbox', { name: 'YAML' });
  const apply = screen.getByRole('button', { name: 'Apply YAML' });
  const initial = (source as HTMLTextAreaElement).value;
  fireEvent.change(source, { target: { value: 'name: Incomplete' } });
  expect(apply).toBeDisabled();
  expect(onChange).toHaveBeenLastCalledWith('name: Incomplete');
  fireEvent.change(source, { target: { value: initial } });
  expect(onChange).toHaveBeenLastCalledWith(undefined);
  fireEvent.change(source, { target: { value: valid } });
  expect(onApply).not.toHaveBeenCalled();
  await user.click(apply);
  expect(onApply).toHaveBeenCalledWith(
    expect.objectContaining({
      id: 'workflow-id',
      version: 7,
      name: 'Edited',
      nodes: [{ kind: 'Script', scriptId: 'check' }],
    }),
  );
});

it('confirms import before replacing text and still requires Apply', async () => {
  const onApply = vi.fn();
  const user = userEvent.setup();
  render(<Editor onChange={vi.fn()} onApply={onApply} />);
  const source = screen.getByRole('textbox', { name: 'YAML' });
  const upload = Object.assign(new File([valid], 'example.yaml'), { text: async () => valid });
  await user.upload(screen.getByLabelText('Workflow YAML file'), upload);
  const confirm = await screen.findByRole('button', { name: 'Import YAML' });
  expect(source).not.toHaveValue(valid);
  await user.click(confirm);
  expect(source).toHaveValue(valid);
  expect(onApply).not.toHaveBeenCalled();
});

it('scopes editor hints to workflow YAML and follows the visual node registry and limits', () => {
  expect(workflowYamlSchema.fileMatch).toEqual(['file:///workflow.yaml']);
  const { properties } = workflowYamlSchema.schema;
  expect(properties.parallelism.maximum).toBe(maxParallelism);
  expect(properties.steps.maxItems).toBe(maxSteps);
  const step = properties.steps.items;
  expect(step).toMatchObject({
    additionalProperties: false,
    properties: {
      delay: { type: 'integer', minimum: 1, maximum: maxDelay },
      script: { type: 'string' },
      stackAction: {
        type: 'object',
        required: ['stack', 'action'],
        properties: {
          stack: { type: 'string' },
          action: { enum: expect.arrayContaining(['Start', 'Stop', 'Pause', 'Resume', 'Restart']) },
        },
      },
      backup: { enum: [true] },
      condition: { enum: ['Success', 'Failure', 'Always'] },
    },
  });
  for (const action of Object.values(registry)) {
    expect(step).toMatchObject({
      properties: { [action.yaml]: { description: expect.stringContaining(action.help) } },
    });
  }
});
