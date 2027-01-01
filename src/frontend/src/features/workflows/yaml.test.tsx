import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { ComponentProps } from 'react';
import type { MonacoEditor } from '@/lib/monaco';
import { WorkflowYaml } from './yaml';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({ value, onValueChange }: ComponentProps<typeof MonacoEditor>) => (
    <textarea aria-label="YAML" value={value} onChange={(event) => onValueChange?.(event.target.value)} />
  ),
}));

const catalog = {
  scripts: [{ value: 'check', label: 'Verify' }],
  deployments: [],
  policies: [],
  rules: [],
  stacks: [],
};
const definition = { id: 'workflow-id', version: 7, name: 'Initial', nodes: [] };
const valid = 'name: Edited\nsteps:\n  - script: Verify\n';

it('keeps invalid edits separate and applies a valid document against the current revision', async () => {
  const onDirtyChange = vi.fn();
  const onApply = vi.fn();
  const user = userEvent.setup();
  render(<WorkflowYaml definition={definition} catalog={catalog} onDirtyChange={onDirtyChange} onApply={onApply} />);
  const source = screen.getByRole('textbox', { name: 'YAML' });
  const apply = screen.getByRole('button', { name: 'Apply YAML' });
  const initial = (source as HTMLTextAreaElement).value;
  fireEvent.change(source, { target: { value: 'name: Incomplete' } });
  expect(apply).toBeDisabled();
  expect(onDirtyChange).toHaveBeenLastCalledWith(true);
  fireEvent.change(source, { target: { value: initial } });
  expect(onDirtyChange).toHaveBeenLastCalledWith(false);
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
  render(<WorkflowYaml definition={definition} catalog={catalog} onDirtyChange={vi.fn()} onApply={onApply} />);
  const source = screen.getByRole('textbox', { name: 'YAML' });
  const upload = Object.assign(new File([valid], 'example.yaml'), { text: async () => valid });
  await user.upload(screen.getByLabelText('Workflow YAML file'), upload);
  const confirm = await screen.findByRole('button', { name: 'Import YAML' });
  expect(source).not.toHaveValue(valid);
  await user.click(confirm);
  expect(source).toHaveValue(valid);
  expect(onApply).not.toHaveBeenCalled();
});
