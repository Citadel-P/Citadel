import { ScriptRunStatus, ScriptRunTrigger, AuthorizedScript, ResourceControlState } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { fireEvent, screen } from '@testing-library/react';
import { ScriptDropdownActions, ScriptInfoActions } from './actions';
import { ScriptRunProvider } from './run-inputs';
import { ScriptsTable } from './table';

const open = vi.hoisted(() => vi.fn());
vi.mock('@/lib/atoms', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/atoms')>()),
  useTaskSheet: () => ({ open }),
}));

const createScript = (enabled: boolean): AuthorizedScript => ({
  executor: { kind: 'Core' },
  capabilities: { canRead: true, canWrite: true, canExecute: true },
  id: '019fbf2c-1c80-790f-a50a-11bbec0241d3',
  name: enabled ? 'Enabled script' : 'Disabled script',
  enabled,
  description: null,
  code: '',
  defaultArgsJson: '{}',
  scheduleCron: null,
  scheduleTimeZone: 'UTC',
  webhook: null,
  timeoutSeconds: 300,
  alertOnFailure: false,
  runAsActorId: 'actor-id',
  lastScheduledRunAt: null,
  currentRunId: null,
  rowVersion: 1,
  createdByActorId: 'actor-id',
  createdAt: '2026-09-29T00:00:00Z',
  updatedAt: '2026-09-29T00:00:00Z',
  scheduleEnabled: false,
  controlState: ResourceControlState.Idle,
  latestRun: {
    attemptId: null,
    executorId: null,
    cleanupPending: false,
    id: 'run-id',
    scriptId: 'script-id',
    scriptName: 'Script',
    trigger: ScriptRunTrigger.Manual,
    runAsActorId: 'actor-id',
    triggeredByActorId: null,
    argsJson: '{}',
    codeSnapshot: null,
    codeHash: '',
    timeoutSeconds: 300,
    startedAt: null,
    finishedAt: null,
    durationMs: null,
    exitCode: 0,
    logs: null,
    errorMessage: null,
    status: ScriptRunStatus.Succeeded,
    queuedAt: '2026-08-02T00:00:00Z',
  },
  tags: [],
});

describe('ScriptsTable', () => {
  it('shows the most recently created Script first and keeps explicit column sorting available', async () => {
    const earlier = { ...createScript(true), id: 'old', name: 'Alpha', createdAt: '2026-07-01T10:00:00Z' };
    const later = { ...createScript(true), id: 'new', name: 'Zulu', createdAt: '2026-07-01T11:00:00Z' };
    const items = [earlier, later];
    const { user } = renderCitadel(<ScriptsTable items={items} actions={{}} isLoading={false} />);
    const names = () => screen.getAllByRole('link').map((link) => link.textContent);
    expect(names()).toEqual(['Zulu', 'Alpha']);
    expect(items[0]).toBe(earlier);
    await user.click(screen.getByText('Name'));
    expect(names()).toEqual(['Alpha', 'Zulu']);
  });

  it('keeps the input prompt open after dismissing the dropdown and sends only typed overrides', async () => {
    const { defaultArgsJson: _defaults, ...summary } = createScript(true);
    const contract = {
      inputs: { image: 'string', flags: 'string[]', dryRun: 'boolean' },
      defaults: ['image'],
      outputs: {},
    };
    const { user } = renderCitadel(
      <ScriptRunProvider>
        <ScriptsTable
          items={[{ ...summary, contract }]}
          actions={{ run: ScriptDropdownActions.run }}
          isLoading={false}
        />
      </ScriptRunProvider>,
    );
    await user.click(screen.getByRole('button', { name: 'Open menu' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Run' }));
    const submit = await screen.findByRole('button', { name: 'Run Script' });
    expect(screen.getByRole('textbox', { name: 'image' })).toHaveAttribute('placeholder', 'Saved default');
    expect(submit).toBeDisabled();
    await user.click(screen.getByRole('combobox', { name: 'dryRun' }));
    await user.click(screen.getByRole('option', { name: 'False' }));
    await user.click(screen.getByRole('button', { name: 'Add item' }));
    const flags = screen.getByRole('textbox', { name: 'flags item 1' });
    fireEvent.change(flags, { target: { value: 'api_key=sample' } });
    expect(submit).toBeDisabled();
    fireEvent.change(flags, { target: { value: 'staging' } });
    await user.click(submit);
    expect(open).toHaveBeenCalledWith({
      kind: 'scriptRun',
      payload: {
        id: summary.id,
        name: summary.name,
        mode: 'run',
        argsJson: { dryRun: false, flags: ['staging'] },
        timeoutSeconds: null,
      },
    });
  });

  it('prefills saved inputs on the Script page and submits only changed values', async () => {
    const resource = {
      ...createScript(true),
      contract: { inputs: { tag: 'string', limit: 'number', dryRun: 'boolean', flags: 'string[]' }, outputs: {} },
      defaultArgsJson: JSON.stringify({ tag: '1.27', limit: 0, dryRun: false, flags: ['stable'] }),
    };
    const { user } = renderCitadel(<ScriptInfoActions.run resource={resource} />);
    await user.click(screen.getByRole('button', { name: 'Run' }));
    const tag = screen.getByRole('textbox', { name: 'tag' });
    expect(tag).toHaveValue('1.27');
    expect(screen.getByRole('spinbutton', { name: 'limit' })).toHaveValue(0);
    expect(screen.getByRole('combobox', { name: 'dryRun' })).toHaveTextContent('False');
    expect(screen.getByRole('textbox', { name: 'flags item 1' })).toHaveValue('stable');
    fireEvent.change(tag, { target: { value: '1.28' } });
    await user.click(screen.getByRole('button', { name: 'Reset tag to default' }));
    expect(tag).toHaveValue('1.27');
    await user.click(screen.getByRole('combobox', { name: 'dryRun' }));
    await user.click(screen.getByRole('option', { name: 'True' }));
    await user.click(screen.getByRole('button', { name: 'Remove flags item 1' }));
    await user.click(screen.getByRole('button', { name: 'Run Script' }));
    expect(open).toHaveBeenCalledWith({
      kind: 'scriptRun',
      payload: {
        id: resource.id,
        name: resource.name,
        mode: 'run',
        argsJson: { dryRun: true, flags: [] },
        timeoutSeconds: null,
      },
    });
  });

  it('keeps one-click Run for scripts without declared inputs', async () => {
    const resource = createScript(true);
    const { user } = renderCitadel(<ScriptInfoActions.run resource={resource} />);
    await user.click(screen.getByRole('button', { name: 'Run' }));
    expect(open).toHaveBeenCalledWith({
      kind: 'scriptRun',
      payload: { id: resource.id, name: resource.name, mode: 'run', argsJson: null, timeoutSeconds: null },
    });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('shows the disabled state instead of a successful last-run status for a disabled script', async () => {
    const { user } = renderCitadel(<ScriptsTable items={[createScript(false)]} actions={{}} isLoading={false} />);

    const indicator = screen.getByRole('link', { name: 'Disabled script' }).previousElementSibling;

    expect(indicator).toHaveClass('bg-status-neutral');
    expect(indicator).not.toHaveClass('bg-status-success');
    await user.hover(indicator!);
    expect(await screen.findByRole('tooltip')).toHaveTextContent('Disabled');
  });

  it('shows Enabled instead of the last-run result for an enabled script', async () => {
    const { user } = renderCitadel(<ScriptsTable items={[createScript(true)]} actions={{}} isLoading={false} />);

    const indicator = screen.getByRole('link', { name: 'Enabled script' }).previousElementSibling;

    expect(indicator).toHaveClass('bg-status-success');
    await user.hover(indicator!);
    expect(await screen.findByRole('tooltip')).toHaveTextContent('Enabled');
  });
});
