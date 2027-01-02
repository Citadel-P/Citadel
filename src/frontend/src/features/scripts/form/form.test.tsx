import { AuthorizedScript, ResourceControlState } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { Route, Routes } from 'react-router';
import { ScriptForm } from './form';

const mocks = vi.hoisted(() => ({
  open: vi.fn(),
  save: vi.fn(),
  create: vi.fn(),
  update: vi.fn(),
  mutate: vi.fn(),
  detect: vi.fn(),
  read: vi.fn(),
  paid: false,
}));

vi.mock('@/features/license/use-license-entitlements', () => ({
  useLicenseEntitlements: () => ({
    hasCapability: () => mocks.paid,
  }),
}));

vi.mock('@/lib/hooks', () => ({
  useRead: (...args: unknown[]) => mocks.read(...args) ?? { data: undefined, isFetching: false },
  useMutate: () => ({ mutateAsync: mocks.mutate, savePrivate: mocks.detect }),
  useSaveResource: (options: { onCreate: (payload: unknown) => unknown; onUpdate: (payload: unknown) => unknown }) => {
    mocks.create.mockImplementation(options.onCreate);
    mocks.update.mockImplementation(options.onUpdate);
    return { save: mocks.save, isPending: false };
  },
}));

vi.mock('@/lib/atoms', () => ({
  useTaskSheet: () => ({ open: mocks.open }),
}));

vi.mock('@/lib/monaco', () => ({
  useScriptEditor: vi.fn(),
  MonacoDiff: () => null,
  MonacoEditor: ({ value, filename, onValueChange }: any) => (
    <textarea aria-label={filename} value={value} onChange={(event) => onValueChange(event.target.value)} />
  ),
}));

vi.mock('@/components/custom/common', () => ({
  ResourceSelectorField: ({ placeholder }: { placeholder?: string }) => (placeholder ? <div>{placeholder}</div> : null),
}));

vi.mock('@/components/custom/timezone-select', () => ({
  TimezoneSelectField: ({ disabled }: { disabled: boolean }) => <select disabled={disabled} />,
}));

vi.mock('@/features/tags/components', () => ({
  ResourceTagSelector: () => null,
}));

const script: AuthorizedScript = {
  executor: { kind: 'Core' },
  id: '019fb442-8b08-7fea-b21d-6ea46f42da21',
  name: 'Prune images',
  description: null,
  code: 'console.log("prune");',
  defaultArgsJson: '{}',
  enabled: false,
  scheduleEnabled: false,
  scheduleCron: '0 12 * * *',
  scheduleTimeZone: 'UTC',
  webhook: null,
  timeoutSeconds: 300,
  alertOnFailure: true,
  runAsActorId: '019fb442-8b08-7fea-b21d-6ea46f42da22',
  lastScheduledRunAt: null,
  controlState: ResourceControlState.Idle,
  currentRunId: null,
  rowVersion: 1,
  latestRun: null,
  createdByActorId: '019fb442-8b08-7fea-b21d-6ea46f42da23',
  createdAt: '2026-07-30T00:00:00Z',
  updatedAt: '2026-07-30T00:00:00Z',
  tags: [],
  capabilities: {
    canRead: true,
    canWrite: true,
    canExecute: false,
  },
};

describe('ScriptForm licensing', () => {
  beforeEach(() => {
    mocks.paid = false;
    localStorage.clear();
    mocks.open.mockClear();
    mocks.save.mockClear();
    mocks.mutate.mockClear();
    mocks.detect.mockReset();
    mocks.read.mockReset();
  });

  it('locks only Automatic without the entitlement', async () => {
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={script} />);
    await user.click(screen.getByRole('combobox', { name: 'Run on' }));
    expect(screen.getByRole('option', { name: /Automatic/ })).toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByRole('option', { name: /Core/ })).not.toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByRole('option', { name: /Specific agent/ })).not.toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByRole('option', { name: /Automatic/ })).toHaveTextContent('Team');
  });

  it.each(['Core', 'Automatic'] as const)('clears changes after switching from %s to Agent and back', async (kind) => {
    mocks.paid = true;
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={{ ...script, executor: { kind } }} />);

    await user.click(screen.getByRole('combobox', { name: 'Run on' }));
    await user.click(screen.getByRole('option', { name: /Specific agent/ }));
    expect(screen.getByText('Select agent')).toBeVisible();
    expect(screen.getAllByRole('button', { name: 'Preview Changes' })[0]).toBeEnabled();

    await user.click(screen.getByRole('combobox', { name: 'Run on' }));
    await user.click(screen.getByRole('option', { name: new RegExp(kind) }));

    expect(screen.queryByText('Select agent')).not.toBeInTheDocument();
    for (const button of screen.getAllByRole('button', { name: /^(Save|Preview Changes)$/ })) {
      expect(button).toBeDisabled();
    }
  });

  it('drops the saved agent ID when changing to Core', async () => {
    const { user } = renderCitadel(
      <ScriptForm mode="edit" resource={{ ...script, executor: { kind: 'Agent', agentId: script.id } }} />,
    );
    await user.click(screen.getByRole('combobox', { name: 'Run on' }));
    await user.click(screen.getByRole('option', { name: /Core/ }));
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);

    expect(mocks.save).toHaveBeenCalledWith(expect.objectContaining({ executor: { kind: 'Core' } }));
  });

  it('keeps saved Automatic visible after downgrade and allows switching to Core', async () => {
    const { user } = renderCitadel(
      <ScriptForm mode="edit" resource={{ ...script, executor: { kind: 'Automatic' } }} />,
    );
    expect(
      screen.getByText('Automatic requires Team. Choose Core or a specific agent to run this script.'),
    ).toBeVisible();
    await user.click(screen.getByRole('combobox', { name: 'Run on' }));
    await user.click(screen.getByRole('option', { name: /Core/ }));
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    expect(mocks.save).toHaveBeenCalledWith(expect.objectContaining({ executor: { kind: 'Core' } }));
  });

  it('describes placement choices and saves Automatic without choosing agents', async () => {
    mocks.paid = true;
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={script} />);
    await user.click(screen.getByRole('combobox', { name: 'Run on' }));
    expect(screen.getByText('Run on the Citadel Core server.')).toBeVisible();
    expect(screen.getByText('Always run on the agent you select.')).toBeVisible();
    expect(screen.getByText('Let Citadel choose an eligible agent with available capacity.')).toBeVisible();
    await user.click(screen.getByRole('option', { name: /Specific agent/ }));
    expect(screen.getByText('Select agent')).toBeVisible();
    await user.click(screen.getByRole('combobox', { name: 'Run on' }));
    await user.click(screen.getByRole('option', { name: /Automatic/ }));
    expect(screen.queryByText('Select agent')).not.toBeInTheDocument();
    expect(screen.queryByText('Select eligible agents')).not.toBeInTheDocument();
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    expect(mocks.save).toHaveBeenCalledWith(expect.objectContaining({ executor: { kind: 'Automatic' } }));
  });

  it('validates names and typed defaults before saving a public Script contract', async () => {
    const { user } = renderCitadel(<ScriptForm mode="add" />);
    const save = () => screen.getAllByRole('button', { name: 'Save' })[0];
    const change = (name: string, value: string) =>
      fireEvent.change(screen.getByRole('textbox', { name }), { target: { value } });
    change('Name', 'Report');
    await user.click(screen.getByText('Inputs'));
    await user.click(screen.getByRole('button', { name: 'Add input' }));
    change('input 1 name', 'api_key');
    expect(save()).toBeDisabled();
    change('input 1 name', 'dryRun');
    await user.click(screen.getByRole('combobox', { name: 'input 1 type' }));
    await user.click(screen.getByRole('option', { name: 'Boolean' }));
    change('args.json', '{"dryRun":"false"}');
    expect(save()).toBeDisabled();
    change('args.json', '{"dryRun":false}');
    expect(screen.queryByRole('button', { name: 'Add output' })).not.toBeInTheDocument();
    await waitFor(() => expect(save()).toBeEnabled());
    await user.click(save());
    await mocks.create(mocks.save.mock.calls[0][0]);
    expect(mocks.mutate.mock.calls[0][0].data.contract).toEqual({ inputs: { dryRun: 'boolean' } });
  });

  it('shows saved outputs immediately and submits only the remaining input configuration', async () => {
    const resource = {
      ...script,
      code: 'run.setOutput("count", 42)',
      contract: { inputs: { image: 'string' }, outputs: { count: 'number' } },
    };
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={resource} />);
    expect(screen.getByText('Outputs')).toHaveTextContent('Outputs1');
    expect(screen.getByText('count')).toBeVisible();
    expect(mocks.detect).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Remove input 1' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'script.mts' }), { target: { value: 'console.log("done")' } });
    expect(screen.getByRole('status')).toHaveTextContent('count was removed.');
    expect(screen.getByText('Outputs')).toHaveTextContent('Outputs0');
    mocks.save.mockImplementationOnce((payload) => mocks.update(payload));
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    expect(mocks.mutate.mock.calls[0][0].data.contract).toEqual({ inputs: {} });
  });

  it('removes only the deleted declaration’s default, including the last unused input', async () => {
    const resource = {
      ...script,
      contract: { inputs: { unknown: 'string', count: 'number' }, outputs: {} },
      defaultArgsJson: '{"unknown":"stale","count":0}',
    };
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={resource} />);
    const defaults = screen.getByRole('textbox', { name: 'args.json' });
    await user.click(screen.getByRole('button', { name: 'Remove input 1' }));
    expect(defaults).toHaveValue(JSON.stringify({ count: 0 }, null, 2));
    expect(screen.getByRole('spinbutton', { name: 'count default' })).toHaveValue(0);
    await user.click(screen.getByRole('button', { name: 'Remove input 1' }));
    expect(defaults).toHaveValue('{}');
  });

  it('clears saved references and their defaults, then restores them on undo without dirtying the form', async () => {
    const resource = {
      ...script,
      code: 'const tag: string = args.tag; const n: number = args.count; run.setOutput("image", tag)',
      contract: { inputs: { count: 'number', tag: 'string' }, outputs: { image: 'string' } },
      analysis: {
        inferredInputs: { tag: 'string', count: 'number' },
        references: ['tag', 'count'].map((name) => ({ name, line: 1, column: 8, output: false })),
        truncated: false,
      },
      defaultArgsJson: '{"count":0,"tag":"latest"}',
    };
    mocks.detect.mockResolvedValue({ data: { analysis: resource.analysis, outputs: resource.contract.outputs } });
    renderCitadel(<ScriptForm mode="edit" resource={resource} />);
    const edit = (value: string) =>
      fireEvent.change(screen.getByRole('textbox', { name: 'script.mts' }), { target: { value } });
    const save = () => screen.getAllByRole('button', { name: 'Save' })[0];
    expect(save()).toBeDisabled();
    edit('  ');
    expect(screen.getByText('Inputs')).toHaveTextContent('Inputs0');
    expect(screen.getByText('Outputs')).toHaveTextContent('Outputs0');
    expect(screen.queryByText(/Review workflow inputs/)).toBeNull();
    expect(screen.getByRole('textbox', { name: 'args.json' })).toHaveValue('{}');
    expect(save()).toBeDisabled();
    edit(resource.code);
    await waitFor(() => expect(screen.getByText('Inputs')).toHaveTextContent('Inputs2'), { timeout: 2500 });
    expect(screen.getByText('Outputs')).toHaveTextContent('Outputs1');
    expect(screen.getByRole('spinbutton', { name: 'count default' })).toHaveValue(0);
    expect(screen.getByRole('textbox', { name: 'tag default' })).toHaveValue('latest');
    expect(save()).toBeDisabled();
  });

  it('forgets removed draft defaults when the form is reset', async () => {
    const code = 'const version: number = args.version;';
    const resource = { ...script, contract: { inputs: { manual: 'string' }, outputs: {} } };
    mocks.detect.mockResolvedValue({
      data: {
        outputs: {},
        analysis: {
          references: [{ name: 'version', line: 1, column: 30, output: false }],
          inferredInputs: { version: 'number' },
          truncated: false,
        },
      },
    });
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={resource} />);
    const edit = (name: string, value: string) =>
      fireEvent.change(screen.getByRole('textbox', { name }), { target: { value } });
    edit('args.json', '{"version":42}');
    edit('script.mts', code);
    expect(await screen.findByRole('spinbutton', { name: 'version default' }, { timeout: 2500 })).toHaveValue(42);
    edit('script.mts', '');
    expect(screen.getByText('Inputs')).toHaveTextContent('Inputs1');
    await user.click(screen.getAllByRole('button', { name: 'Reset' })[0]);
    edit('script.mts', code);
    expect(await screen.findByRole('combobox', { name: 'version requirement' }, { timeout: 2500 })).toHaveTextContent(
      'Required',
    );
  });

  it('replaces previously inferred inputs and keeps explicit inputs separate from detected references', async () => {
    const resource = {
      ...script,
      code: 'const count: number = args.count;',
      contract: { inputs: { count: 'number', manual: 'string' }, outputs: {} },
      analysis: {
        inferredInputs: { count: 'number' },
        references: [{ name: 'count', line: 1, column: 28, output: false }],
        truncated: false,
      },
      defaultArgsJson: '{"count":0,"manual":"keep"}',
    };
    mocks.detect.mockResolvedValue({
      data: {
        outputs: {},
        analysis: {
          references: [{ name: 'ready', output: false, line: 1, column: 29 }],
          inferredInputs: { ready: 'boolean' },
          truncated: false,
        },
      },
    });
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={resource} />);
    const change = (value: string) =>
      fireEvent.change(screen.getByRole('textbox', { name: 'script.mts' }), { target: { value } });
    change('');
    expect(screen.getByText('Inputs')).toHaveTextContent('Inputs1');
    expect(screen.getByText('Unused')).toBeVisible();
    change('const ready: boolean = args.ready;');
    await screen.findByText('ready', {}, { timeout: 2500 });
    expect(screen.getByRole('combobox', { name: 'input 2 type' })).toHaveTextContent('Boolean');
    mocks.save.mockImplementationOnce((payload) => mocks.update(payload));
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    const data = mocks.mutate.mock.calls[0][0].data;
    expect(data.contract.inputs).toEqual({ manual: 'string', ready: 'boolean' });
    expect(JSON.parse(data.defaultArgsJson)).toEqual({ manual: 'keep' });
  });

  it('configures a detected input and edits its default through the same FormBuilder draft', async () => {
    const resource = {
      ...script,
      code: 'console.log(args.keep);\nconsole.log(args.keep)',
      defaultArgsJson: '{"keep":0}',
      analysis: {
        references: [1, 2].map((line) => ({ line, column: 18, name: 'keep', output: false })),
        truncated: false,
      },
    };
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={resource} />);
    expect(screen.getByText('2 references')).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Next reference line' }));
    expect(screen.getByRole('button', { name: 'Line 2' })).toBeVisible();
    expect(mocks.detect).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Configure' }));
    expect(screen.getByRole('combobox', { name: 'input 1 type' })).toHaveTextContent('Number');
    fireEvent.change(screen.getByRole('spinbutton', { name: 'keep default' }), { target: { value: '' } });
    expect(screen.getByRole('alert')).toHaveTextContent('Enter a finite number');
    expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled();
    fireEvent.change(screen.getByRole('spinbutton', { name: 'keep default' }), { target: { value: '4' } });
    expect(JSON.parse((screen.getByRole('textbox', { name: 'args.json' }) as HTMLTextAreaElement).value)).toEqual({
      keep: 4,
    });
    mocks.save.mockImplementationOnce((payload) => mocks.update(payload));
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    expect(mocks.mutate.mock.calls[0][0].data.contract).toEqual({ inputs: { keep: 'number' } });
  });

  it('keeps the inferred number type while its default is incomplete', async () => {
    const analysis = {
      references: [{ name: 'version', output: false, line: 1, column: 30 }],
      inferredInputs: { version: 'number' },
      truncated: false,
    };
    mocks.detect.mockResolvedValue({ data: { outputs: {}, analysis } });
    const { user } = renderCitadel(<ScriptForm mode="add" />);
    const change = (name: string, value: string) =>
      fireEvent.change(screen.getByRole('textbox', { name }), { target: { value } });
    change('Name', 'test-version');
    change('script.mts', 'const version: number = args.version;');
    const type = () => screen.getByRole('combobox', { name: 'input 1 type' });
    const save = () => screen.getAllByRole('button', { name: 'Save' })[0];
    await waitFor(() => expect(type()).toHaveTextContent('Number'), { timeout: 2500 });
    await user.click(screen.getByRole('combobox', { name: 'version requirement' }));
    await user.click(await screen.findByRole('option', { name: 'Use default' }));
    const input = screen.getByRole('spinbutton', { name: 'version default' });
    await user.clear(input);
    expect(type()).toHaveTextContent('Number');
    expect(save()).toBeDisabled();
    expect(screen.getByRole('alert')).toHaveTextContent('Enter a finite number');
    await user.type(input, '42');
    expect(save()).toBeEnabled();
    expect(JSON.parse((screen.getByRole('textbox', { name: 'args.json' }) as HTMLTextAreaElement).value)).toEqual({
      version: 42,
    });
    change('args.json', '{"version":"invalid"}');
    expect(type()).toHaveTextContent('Number');
    expect(save()).toBeDisabled();
  });

  it('keeps inputs on partial previews, then clears a stale type when the code is ambiguous', async () => {
    const references = [{ name: 'limit', output: false, line: 1, column: 24 }];
    const preview = (analysis: object) => ({ data: { outputs: {}, analysis } });
    mocks.detect
      .mockResolvedValueOnce(preview({ references, inferredInputs: { limit: 'number' }, truncated: false }))
      .mockResolvedValueOnce(preview({ references: [], truncated: true, issue: 'Line 1 · Incomplete expression' }))
      .mockResolvedValue(preview({ references, truncated: false }));
    renderCitadel(<ScriptForm mode="add" />);
    const edit = (value: string) =>
      fireEvent.change(screen.getByRole('textbox', { name: 'script.mts' }), { target: { value } });
    const type = () => screen.getByRole('combobox', { name: 'input 1 type' });
    edit('const n: number = args.limit;');
    await waitFor(() => expect(type()).toHaveTextContent('Number'), { timeout: 2500 });
    edit('const n = ; console.log(args.limit)');
    expect(await screen.findByText(/Incomplete expression/, {}, { timeout: 2500 })).toBeVisible();
    expect(type()).toHaveTextContent('Number');
    expect(screen.queryByText(/Showing the first 512/)).toBeNull();
    edit('console.log(args.limit);');
    await waitFor(() => expect(type()).toHaveTextContent('Choose type'), { timeout: 2500 });
    expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled();
  });

  it('fills detected inputs on create, waits for unknown types and preserves overrides after code edits', async () => {
    const names = ['image', 'ready', 'version', 'tags', 'timestamp', 'limit'];
    const analysis = {
      references: names.map((name, i) => ({ name, output: false, line: i + 1, column: 6 })),
      inferredInputs: { image: 'string', ready: 'boolean', version: 'number', tags: 'string[]' },
      truncated: false,
    };
    mocks.detect.mockResolvedValue({ data: { outputs: {}, analysis } });
    const { user } = renderCitadel(<ScriptForm mode="add" />);
    const save = () => screen.getAllByRole('button', { name: 'Save' })[0];
    const change = (name: string, value: string) =>
      fireEvent.change(screen.getByRole('textbox', { name }), { target: { value } });
    change('Name', 'verify-image');
    change('args.json', '{"limit":2}');
    const code = names.map((name) => 'args.' + name).join('\n');
    change('script.mts', code);
    expect(save()).toBeDisabled();
    const type = (n: number) => screen.getByRole('combobox', { name: 'input ' + n + ' type' });
    await waitFor(() => expect(type(1)).toHaveTextContent('Text'), { timeout: 2500 });
    expect(type(2)).toHaveTextContent('Boolean');
    expect(type(3)).toHaveTextContent('Number');
    expect(type(4)).toHaveTextContent('List of text');
    expect(type(5)).toHaveTextContent('Choose type');
    expect(type(6)).toHaveTextContent('Number');
    expect(save()).toBeDisabled();
    await user.click(type(5));
    await user.click(await screen.findByRole('option', { name: 'Text' }));
    expect(save()).toBeEnabled();
    change('script.mts', code + '\n// updated');
    await waitFor(() => expect(mocks.detect).toHaveBeenCalledTimes(2), { timeout: 2500 });
    await waitFor(() => expect(save()).toBeEnabled());
    expect(type(5)).toHaveTextContent('Text');
    await user.click(save());
    await mocks.create(mocks.save.mock.calls[0][0]);
    expect(mocks.mutate.mock.calls[0][0].data.contract).toEqual({
      inputs: { ...analysis.inferredInputs, timestamp: 'string', limit: 'number' },
    });
  });

  it('restores manual choices from a draft and removes obsolete inferred inputs when the code changes', async () => {
    const analysis = {
      references: ['ready', 'version'].map((name) => ({ name, line: 1, column: 8, output: false })),
      inferredInputs: { ready: 'boolean', version: 'number' },
      truncated: false,
    };
    mocks.detect.mockResolvedValue({ data: { outputs: {}, analysis } });
    const auth = { accessToken: 'header.' + btoa(JSON.stringify({ sub: 'demo' })) + '.signature' };
    const first = renderCitadel(<ScriptForm mode="add" />, { auth });
    const code = () => screen.getByRole('textbox', { name: 'script.mts' });
    fireEvent.change(code(), { target: { value: 'args.ready === true && args.version === 42' } });
    const type = () => screen.getByRole('combobox', { name: 'input 1 type' });
    await waitFor(() => expect(type()).toHaveTextContent('Boolean'), { timeout: 2500 });
    await first.user.click(type());
    await first.user.click(await screen.findByRole('option', { name: 'Text' }));
    first.unmount();
    renderCitadel(<ScriptForm mode="add" />, { auth });
    expect(await screen.findByText(/Restored your settings/)).toBeVisible();
    await waitFor(() => expect(mocks.detect).toHaveBeenCalledTimes(2), { timeout: 2500 });
    expect(type()).toHaveTextContent('Text');
    expect(screen.getByRole('combobox', { name: 'input 2 type' })).toHaveTextContent('Number');
    fireEvent.change(code(), { target: { value: 'console.log("done")' } });
    expect(type()).toHaveTextContent('Text');
    expect(screen.queryByRole('combobox', { name: 'input 2 type' })).toBeNull();
  });

  it('offers one explicit correction for existing text declarations without making the form dirty on open', async () => {
    const resource = {
      ...script,
      code: 'if (args.ready !== true || args.version !== 42) throw Error()',
      contract: { inputs: { ready: 'string', version: 'string' }, outputs: {} },
      analysis: {
        references: ['ready', 'version'].map((name) => ({ name, line: 1, column: 10, output: false })),
        inferredInputs: { ready: 'boolean', version: 'number' },
        truncated: false,
      },
    };
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={resource} />);
    const save = () => screen.getAllByRole('button', { name: 'Save' })[0];
    expect(save()).toBeDisabled();
    expect(screen.getByRole('combobox', { name: 'input 1 type' })).toHaveTextContent('Text');
    await user.click(screen.getByRole('button', { name: 'Apply suggested types' }));
    expect(screen.getByRole('combobox', { name: 'input 1 type' })).toHaveTextContent('Boolean');
    expect(screen.getByRole('combobox', { name: 'input 2 type' })).toHaveTextContent('Number');
    mocks.save.mockImplementationOnce((payload) => mocks.update(payload));
    await user.click(save());
    expect(mocks.mutate.mock.calls[0][0].data.contract).toEqual({ inputs: resource.analysis.inferredInputs });
  });

  it('allows free-form JSON and never changes an existing untyped Script implicitly', async () => {
    const resource = {
      ...script,
      code: 'if (args.ready !== true) throw Error()',
      defaultArgsJson: '{"ready":false}',
      analysis: {
        references: [{ name: 'ready', line: 1, column: 10, output: false }],
        inferredInputs: { ready: 'boolean' },
        truncated: false,
      },
    };
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={resource} />);
    expect(screen.queryByRole('combobox', { name: 'input 1 type' })).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Use detected inputs' }));
    expect(screen.getByRole('combobox', { name: 'input 1 type' })).toHaveTextContent('Boolean');
    await user.click(screen.getByRole('button', { name: 'Use free-form JSON' }));
    expect(screen.getByRole('textbox', { name: 'args.json' })).toHaveValue('{"ready":false}');
    expect(screen.queryByRole('combobox', { name: 'input 1 type' })).toBeNull();
    expect(mocks.detect).not.toHaveBeenCalled();
  });

  it('does not restore previously removed inputs after switching to free-form JSON', async () => {
    const preview = (name: string) => ({
      data: {
        outputs: {},
        analysis: {
          references: [{ name, line: 1, column: 25, output: false }],
          inferredInputs: { [name]: 'string' },
          truncated: false,
        },
      },
    });
    mocks.detect
      .mockResolvedValueOnce(preview('image'))
      .mockResolvedValueOnce(preview('tag'))
      .mockResolvedValue(preview('image'));
    const { user } = renderCitadel(<ScriptForm mode="add" />);
    const edit = (name: string) =>
      fireEvent.change(screen.getByRole('textbox', { name: 'script.mts' }), {
        target: { value: 'const v: string = args.' + name },
      });
    edit('image');
    await screen.findByRole('combobox', { name: 'image requirement' }, { timeout: 2500 });
    edit('tag');
    await screen.findByRole('combobox', { name: 'tag requirement' }, { timeout: 2500 });
    await user.click(screen.getByRole('button', { name: 'Use free-form JSON' }));
    edit('image');
    await screen.findByText('image', {}, { timeout: 2500 });
    expect(screen.queryByRole('combobox', { name: 'input 1 type' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Use detected inputs' })).toBeEnabled();
  });

  it('keeps reference navigation available on a blocking preview error without reporting spurious removals', async () => {
    mocks.detect.mockResolvedValueOnce({
      data: {
        outputs: {},
        analysis: {
          truncated: false,
          issue: 'Line 1 · Configure the “tag” input.',
          references: [{ name: 'tag', line: 1, column: 28, output: false }],
        },
      },
    });
    const resource = { ...script, contract: { inputs: {}, outputs: { image: 'string' } } };
    renderCitadel(<ScriptForm mode="edit" resource={resource} />);
    fireEvent.change(screen.getByRole('textbox', { name: 'script.mts' }), {
      target: { value: 'run.setOutput("image", args.tag)' },
    });
    expect(await screen.findByText('Configure the “tag” input.', {}, { timeout: 2500 })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Configure' })).toBeVisible();
    expect(screen.queryByText(/was removed/)).toBeNull();
    expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled();
  });

  it('debounces drafts, ignores obsolete output previews and validates code through FormBuilder', async () => {
    let resolveSlow!: (v: unknown) => void;
    const slow = new Promise<unknown>((resolve) => {
      resolveSlow = resolve;
    });
    mocks.detect
      .mockReturnValueOnce(slow)
      .mockResolvedValueOnce({ data: { outputs: { verified: 'boolean' } } })
      .mockRejectedValueOnce({ status: 400, error: { detail: 'Line 1 · Use a literal output name.' } });
    renderCitadel(<ScriptForm mode="edit" resource={script} />);
    const change = (value: string) =>
      fireEvent.change(screen.getByRole('textbox', { name: 'script.mts' }), { target: { value } });
    change('run.setOutput(');
    change('run.setOutput("previous", 42)');
    await waitFor(() => expect(mocks.detect).toHaveBeenCalledTimes(1), { timeout: 2500 });
    expect(mocks.detect.mock.calls[0][0].data).toEqual({
      code: 'run.setOutput("previous", 42)',
      scriptId: script.id,
      contract: { inputs: {} },
    });
    change('run.setOutput("verified", true)');
    expect(mocks.detect.mock.calls[0][0].params.signal.aborted).toBe(true);
    expect(await screen.findByText('verified', {}, { timeout: 2500 })).toBeVisible();
    resolveSlow({ data: { outputs: { previous: 'number' } } });
    expect(screen.getByText('Boolean')).toBeVisible();
    expect(screen.queryByText('previous')).not.toBeInTheDocument();
    change('run.setOutput(args.key, true)');
    await waitFor(() => expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled(), { timeout: 2500 });
    expect(screen.getAllByText(/Use a literal output name/).length).toBeGreaterThan(0);
    change('console.log("done")');
    await waitFor(() => expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeEnabled());
  });

  it('tests with typed inputs and edited defaults, and blocks testing unsaved declarations', async () => {
    const resource = {
      ...script,
      contract: { inputs: { keep: 'number', dryRun: 'boolean', tag: 'string' }, outputs: {} },
      capabilities: { canRead: true, canWrite: true, canExecute: true },
    };
    const { user } = renderCitadel(
      <Routes>
        <Route path="/scripts/edit/:id" element={<ScriptForm mode="edit" resource={resource} />} />
      </Routes>,
      { route: `/scripts/edit/${script.id}` },
    );
    fireEvent.change(screen.getByRole('textbox', { name: 'args.json' }), {
      target: { value: '{"dryRun":false,"tag":"1.27"}' },
    });
    await user.click(screen.getByRole('button', { name: 'Test Draft' }));
    const dialog = within(await screen.findByRole('dialog'));
    const tag = dialog.getByRole('textbox', { name: 'tag' });
    expect(tag).toHaveValue('1.27');
    fireEvent.change(tag, { target: { value: '1.28' } });
    const submit = dialog.getByRole('button', { name: 'Test Draft' });
    expect(submit).toBeDisabled();
    await user.type(dialog.getByRole('spinbutton', { name: 'keep' }), '0');
    await user.click(submit);
    expect(mocks.open).toHaveBeenCalledWith({
      kind: 'scriptRun',
      payload: { id: script.id, name: script.name, mode: 'test', argsJson: { dryRun: false, keep: 0, tag: '1.28' } },
    });
    await user.click(screen.getByRole('button', { name: 'Add input' }));
    expect(screen.getByRole('button', { name: 'Test Draft' })).toBeDisabled();
    expect(mocks.save).not.toHaveBeenCalled();
  });

  it('tests edited code and arguments without saving the script', async () => {
    const { user } = renderCitadel(
      <Routes>
        <Route
          path="/scripts/edit/:id"
          element={
            <ScriptForm
              mode="edit"
              resource={{
                ...script,
                capabilities: { ...script.capabilities, canRead: true, canWrite: true, canExecute: true },
              }}
            />
          }
        />
      </Routes>,
      { route: `/scripts/edit/${script.id}` },
    );
    fireEvent.change(screen.getByRole('textbox', { name: 'script.mts' }), {
      target: { value: 'console.log("draft");' },
    });
    fireEvent.change(screen.getByRole('textbox', { name: 'args.json' }), {
      target: { value: '{"draft":true}' },
    });
    expect(screen.getByRole('button', { name: 'Test Draft' })).toBeEnabled();
    await user.click(screen.getByRole('button', { name: 'Test Draft' }));
    expect(mocks.open).toHaveBeenCalledWith({
      kind: 'scriptRun',
      payload: {
        id: script.id,
        name: script.name,
        mode: 'test',
        code: 'console.log("draft");',
        argsJson: '{"draft":true}',
      },
    });
    expect(screen.getByRole('textbox', { name: 'script.mts' })).toHaveValue('console.log("draft");');
    expect(mocks.save).not.toHaveBeenCalled();
    expect(mocks.mutate).not.toHaveBeenCalled();
  });

  it.each([
    ['empty code', { code: ' ' }],
    ['invalid arguments', { defaultArgsJson: '{invalid' }],
    ['a running script', { controlState: ResourceControlState.Processing }],
  ])('disables testing with %s', (_reason, changes) => {
    renderCitadel(
      <ScriptForm
        mode="edit"
        resource={{
          ...script,
          ...changes,
          capabilities: { ...script.capabilities, canRead: true, canWrite: true, canExecute: true },
        }}
      />,
    );
    expect(screen.getByRole('button', { name: 'Test Draft' })).toBeDisabled();
  });

  it('allows Community schedules while keeping webhook activation locked', async () => {
    const { user } = renderCitadel(<ScriptForm mode="edit" resource={script} />, {
      route: `/scripts/${script.id}`,
    });
    const schedule = within(document.getElementById('schedule')!);
    await user.click(schedule.getByRole('switch'));
    expect(schedule.getByRole('textbox', { name: 'Cron' })).toBeEnabled();
    expect(schedule.getByRole('combobox')).toBeEnabled();
    expect(within(document.getElementById('webhook')!).getByRole('switch')).toBeDisabled();
    await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
    expect(mocks.save).toHaveBeenCalledWith(
      expect.objectContaining({ scheduleEnabled: true, scheduleCron: '0 12 * * *' }),
    );
  });

  it('disables draft testing without execute permission', () => {
    renderCitadel(<ScriptForm mode="edit" resource={script} />, {
      route: `/scripts/${script.id}`,
    });

    expect(screen.getByRole('button', { name: 'Test Draft' })).toBeDisabled();
  });
});

it('keeps copied scripts inactive and reviews the edited name before saving', async () => {
  mocks.save.mockClear();
  mocks.read.mockReturnValue({
    data: {
      data: {
        sourceName: script.name,
        draft: {
          name: 'Prune images Copy',
          contract: { inputs: { dryRun: 'boolean' } },
          description: null,
          code: script.code,
          defaultArgsJson: '{}',
          duplicateSourceId: script.id,
          enabled: false,
          scheduleEnabled: false,
          scheduleCron: '0 12 * * *',
          scheduleTimeZone: 'UTC',
          webhook: null,
          timeoutSeconds: 300,
          alertOnFailure: true,
          runAsActorId: null,
          tagIds: [],
        },
      },
    },
    isFetching: false,
  });
  const { user } = renderCitadel(<ScriptForm mode="add" />, {
    route: `/scripts/add?duplicateFrom=${script.id}`,
  });
  const name = await screen.findByDisplayValue('Prune images Copy');
  await user.clear(name);
  await user.type(name, 'Prune staging');
  for (const control of screen.getAllByRole('switch', { name: 'Enabled', checked: false }))
    expect(control).toBeDisabled();
  await user.click(screen.getAllByRole('button', { name: 'Review & create' })[0]);
  const review = await screen.findByRole('dialog', { name: 'Review script copy' });
  expect(review).toHaveTextContent('Prune staging');
  expect(review).toHaveTextContent('It runs as you when enabled.');
  expect(review).not.toHaveTextContent('volume data');
  expect(mocks.save).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Create copy' }));
  expect(mocks.save).toHaveBeenCalledWith(
    expect.objectContaining({
      name: 'Prune staging',
      inputs: [{ name: 'dryRun', type: 'boolean' }],
      duplicateSourceId: script.id,
      enabled: false,
      scheduleEnabled: false,
      runAsActorId: '',
      webhook: null,
    }),
  );
  expect(Object.keys(localStorage).some((key) => key.includes(script.id))).toBe(false);
});

it('uses the active server default for new Scripts and preserves saved Script timeouts', async () => {
  mocks.read.mockImplementation((name: string) =>
    name === 'getApplicationInfo'
      ? { data: { data: { scriptExecution: { defaultTimeoutSeconds: 45, maximumTimeoutSeconds: 90 } } } }
      : undefined,
  );
  const added = renderCitadel(<ScriptForm mode="add" />);
  expect(screen.getByRole('spinbutton', { name: 'Timeout' })).toHaveValue(45);
  added.unmount();
  renderCitadel(<ScriptForm mode="edit" resource={script} />);
  expect(screen.getByRole('spinbutton', { name: 'Timeout' })).toHaveValue(300);
});

describe('Script timeout defaults', () => {
  beforeEach(() => {
    localStorage.clear();
    mocks.read.mockReset();
    mocks.save.mockReset();
    mocks.mutate.mockReset();
  });

  it.each(['pending', 'failed'])('submits without a timeout when application information is %s', async (state) => {
    mocks.read.mockReturnValue({ data: undefined, isFetching: state === 'pending', isError: state === 'failed' });
    const { user } = renderCitadel(<ScriptForm mode="add" />);
    await user.type(screen.getByRole('textbox', { name: 'Name' }), 'Server default script');
    fireEvent.change(screen.getByRole('textbox', { name: 'script.mts' }), { target: { value: 'console.log("ok");' } });
    expect(screen.getByRole('spinbutton', { name: 'Timeout' })).toHaveValue(null);
    const save = screen.getAllByRole('button', { name: 'Save' })[0];
    await waitFor(() => expect(save).toBeEnabled());
    await user.click(save);
    expect(mocks.save).toHaveBeenCalled();
    expect(mocks.save.mock.calls[0][0].timeoutSeconds).toBeUndefined();
    await mocks.create(mocks.save.mock.calls[0][0]);
    expect(mocks.mutate).toHaveBeenCalled();
    const request = JSON.parse(JSON.stringify(mocks.mutate.mock.calls[0][0]));
    expect(request.data).not.toHaveProperty('timeoutSeconds');
  });

  it.each(['0', '-1', '1.5', '61'])('rejects an explicit invalid timeout %s', async (value) => {
    mocks.read.mockImplementation((name: string) =>
      name === 'getApplicationInfo'
        ? { data: { data: { scriptExecution: { defaultTimeoutSeconds: 23, maximumTimeoutSeconds: 60 } } } }
        : undefined,
    );
    const { user } = renderCitadel(<ScriptForm mode="add" />);
    await user.type(screen.getByRole('textbox', { name: 'Name' }), 'Invalid timeout');
    fireEvent.change(screen.getByRole('textbox', { name: 'script.mts' }), { target: { value: 'console.log("ok");' } });
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Timeout' }), { target: { value } });
    await user.tab();
    expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled();
    expect(mocks.save).not.toHaveBeenCalled();
  });

  it('loads late defaults without replacing an explicitly edited timeout on refresh', () => {
    let defaults: { defaultTimeoutSeconds: number; maximumTimeoutSeconds: number } | undefined;
    mocks.read.mockImplementation((name: string) =>
      name === 'getApplicationInfo'
        ? { data: defaults ? { data: { scriptExecution: defaults } } : undefined }
        : undefined,
    );
    const view = renderCitadel(<ScriptForm mode="add" />);
    expect(screen.getByRole('spinbutton', { name: 'Timeout' })).toHaveValue(null);
    defaults = { defaultTimeoutSeconds: 23, maximumTimeoutSeconds: 60 };
    view.rerender(<ScriptForm mode="add" />);
    expect(screen.getByRole('spinbutton', { name: 'Timeout' })).toHaveValue(23);
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Timeout' }), { target: { value: '35' } });
    defaults = { defaultTimeoutSeconds: 24, maximumTimeoutSeconds: 60 };
    view.rerender(<ScriptForm mode="add" />);
    expect(screen.getByRole('spinbutton', { name: 'Timeout' })).toHaveValue(35);
  });
});
