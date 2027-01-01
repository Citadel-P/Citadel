import { UserDateDisplay, UserDateTimeFormat, type ActivityView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { fireEvent, screen } from '@testing-library/react';
import { TaskSheet } from './task-sheet';
import { formatDateTime } from '@/lib/date-time';
import { Operations } from '@/lib/operations';

const mocks = vi.hoisted(() => ({
  savePrivate: vi.fn(),
  workflowRuns: vi.fn(),
  operations: vi.fn(),
  preferences: { dateDisplay: 'Relative', timeZone: 'UTC', dateTimeFormat: 'TwentyFourHour' },
  activity: {
    id: '019ffb55-f35e-7178-91f2-281696860dc8',
    platformId: null,
    resourceId: '019ffb55-f35e-7178-91f2-281696860dc7',
    platformName: '',
    resourceName: 'build-runner',
    platformStatus: 'Offline',
    resourceType: 'ServiceAccount',
    eventType: 'ServiceAccountRenamed',
    status: 'Success',
    createdAt: '2026-08-13T12:00:00Z',
    info: {
      $type: 'ServiceAccountRenamed',
      oldName: 'old-runner',
      newName: 'build-runner',
    },
    actorId: '019ffb55-f35e-7178-91f2-281696860dc9',
    actorName: 'Administrator',
    actorType: 'User',
  } as ActivityView,
}));

vi.mock('@/lib/atoms', () => ({
  useTaskSheet: () => ({
    state: {
      open: true,
      task: { kind: 'activity', payload: { id: mocks.activity.id } },
    },
    close: vi.fn(),
  }),
}));

vi.mock('@/lib/hooks', () => ({
  useMutate: () => ({ savePrivate: mocks.savePrivate }),
  useRead: (resource: string, args: unknown) =>
    resource === 'listWorkflowRuns'
      ? mocks.workflowRuns(args)
      : {
          data: {
            data:
              resource === 'getProfilePreferences'
                ? mocks.preferences
                : resource === 'listOperations'
                  ? (mocks.operations(args) ?? { items: [{ id: 'stack-run', activityId: mocks.activity.id }] })
                  : mocks.activity,
          },
          isLoading: false,
        },
}));

vi.mock('@/lib/monaco', () => ({
  MonacoDiff: ({ original, modified }: { original: unknown; modified: unknown }) => (
    <div data-testid="monaco-diff">
      <pre data-testid="diff-original">{JSON.stringify(original)}</pre>
      <pre data-testid="diff-modified">{JSON.stringify(modified)}</pre>
    </div>
  ),
  MonacoEditor: ({ title, value }: { title: string; value: string }) => (
    <div data-testid="monaco-editor">
      <h3>{title}</h3>
      <pre>{value}</pre>
    </div>
  ),
}));

describe('TaskSheet activity details', () => {
  const initial = { ...mocks };
  beforeEach(() => {
    Object.assign(mocks, initial);
    mocks.savePrivate.mockReset();
  });

  function stackSnapshot(type: string, stackSource: string, release: object, failure = false) {
    const stack = {
      id: mocks.activity.resourceId,
      name: 'project',
      stackSource,
      stackRelease: {
        createdByActorId: 'private-id',
        version: '4',
        spec: { $type: stackSource, updateBehavior: 'Notify', fileSetId: 'internal-id' },
        ...release,
      },
    };
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Stack',
      platformId: 'platform',
      eventType: type,
      status: failure ? 'Failure' : 'Success',
      info: {
        $type: type,
        ...(type === 'StackRollback' ? { newStack: stack } : { stack }),
        result: failure ? { message: 'Port conflict' } : {},
      },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
  }

  it.each([
    ['StackCreated', 'WebEditor', 'Initial configuration'],
    ['StackImported', 'Host', 'Imported configuration'],
    ['StackApplied', 'Git', 'Applied configuration'],
  ])('opens a recorded %s file separately from configuration', async (type, source, title) => {
    mocks.savePrivate.mockResolvedValue({
      data: [{ path: '.env', role: 'environment', changed: false, content: 'MODE=test' }],
    });
    stackSnapshot(type, source, { fileSnapshot: 'Snapshot' });
    expect(await screen.findByText(title)).toBeVisible();
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('MODE=test');
    expect(screen.queryByRole('radio', { name: 'Changes' })).toBeNull();
    expect(mocks.savePrivate).toHaveBeenCalledWith(
      expect.objectContaining({
        stackId: mocks.activity.resourceId,
        data: { stackSource: source, platformId: 'platform', activityId: mocks.activity.id, path: undefined },
      }),
    );
    fireEvent.click(screen.getByRole('button', { name: 'Configuration' }));
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('updateBehavior: Notify');
    expect(screen.getByTestId('monaco-editor')).not.toHaveTextContent(
      /MODE=test|fileSetId|fileSnapshot|createdByActorId/,
    );
  });

  it('identifies a service-only Apply without suggesting that it replaced the full deployment', async () => {
    mocks.savePrivate.mockResolvedValue({
      data: [{ path: 'compose.yaml', role: 'compose', changed: false, content: 'services: {}' }],
    });
    stackSnapshot('StackApplied', 'Host', { fileSnapshot: 'Snapshot', serviceNames: ['worker'] });
    expect(await screen.findByText('Selected services')).toBeVisible();
    expect(screen.getByText('worker')).toBeVisible();
    expect(screen.queryByRole('radio', { name: 'Changes' })).toBeNull();
  });

  it('keeps Web Editor tabs free of badges and compares only changed files and settings', async () => {
    mocks.savePrivate.mockResolvedValue({
      data: [
        { path: 'compose.yml', role: 'compose', changed: false, original: '# same', content: '# same' },
        { path: '.env', role: 'environment', changed: true },
      ],
    });
    stackSnapshot('StackApplied', 'WebEditor', {
      fileSnapshot: 'Compare',
      previousSpec: { $type: 'WebEditor', updateBehavior: 'Disabled' },
    });
    expect(await screen.findByRole('button', { name: 'compose.yml' })).not.toHaveTextContent('Changed');
    expect(screen.getByRole('button', { name: '.env' })).not.toHaveTextContent('Changed');
    const config = screen.getByRole('button', { name: 'Configuration' });
    expect(config).not.toHaveTextContent('Changed');
    fireEvent.click(config);
    fireEvent.click(screen.getByRole('radio', { name: 'Changes' }));
    expect(screen.getByTestId('diff-original')).toHaveTextContent('updateBehavior: Disabled');
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('updateBehavior: Notify');
    expect(screen.getByRole('button', { name: 'Configuration' })).not.toHaveTextContent('Changed');
    expect(screen.queryByRole('button', { name: 'compose.yml' })).toBeNull();
  });

  it('switches between a deployed snapshot and the previous deployment without reloading private text', async () => {
    mocks.savePrivate.mockResolvedValue({
      data: [{ path: 'compose.yaml', role: 'compose', changed: true, original: '# first', content: '# second' }],
    });
    stackSnapshot('StackApplied', 'Host', {
      fileSnapshot: 'Compare',
      previousSpec: { $type: 'Host', updateBehavior: 'Disabled' },
    });
    expect(await screen.findByTestId('monaco-editor')).toHaveTextContent('# second');
    expect(screen.getByTestId('monaco-editor')).not.toHaveTextContent('# first');
    expect(screen.getByRole('button', { name: 'compose.yaml' })).not.toHaveTextContent('Changed');
    expect(screen.getByRole('button', { name: 'Configuration' })).not.toHaveTextContent('Changed');
    fireEvent.click(screen.getByRole('radio', { name: 'Changes' }));
    expect(screen.getByTestId('diff-original')).toHaveTextContent('# first');
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('# second');
    fireEvent.click(screen.getByRole('button', { name: 'Configuration' }));
    expect(screen.getByTestId('diff-original')).toHaveTextContent('updateBehavior: Disabled');
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('updateBehavior: Notify');
    expect(screen.getByTestId('monaco-diff')).not.toHaveTextContent(/previousSpec|fileSetId|driftPolicy/);
    fireEvent.click(screen.getByRole('radio', { name: 'Snapshot' }));
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('name: project');
    expect(mocks.savePrivate).toHaveBeenCalledTimes(1);
  });

  it.each(['Disabled', 'Notify'])('skips unchanged Compose files when comparing a %s deployment', async (previous) => {
    mocks.savePrivate.mockResolvedValue({
      data: [{ path: 'compose.yaml', role: 'compose', changed: false, original: '# same', content: '# same' }],
    });
    stackSnapshot('StackApplied', 'Host', {
      fileSnapshot: 'Compare',
      previousSpec: { $type: 'Host', updateBehavior: previous },
    });
    expect(await screen.findByTestId('monaco-editor')).toHaveTextContent('# same');
    const config = screen.getByRole('button', { name: 'Configuration' });
    expect(config).not.toHaveTextContent('Changed');
    fireEvent.click(screen.getByRole('radio', { name: 'Changes' }));
    expect(screen.queryByText('compose.yaml')).toBeNull();
    if (previous === 'Disabled') {
      expect(screen.getByTestId('diff-original')).toHaveTextContent('updateBehavior: Disabled');
      expect(screen.getByTestId('diff-modified')).toHaveTextContent('updateBehavior: Notify');
    } else {
      expect(screen.getByText('No configuration changes recorded.')).toBeVisible();
      expect(screen.queryByTestId('monaco-diff')).toBeNull();
    }
    fireEvent.click(screen.getByRole('radio', { name: 'Snapshot' }));
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('# same');
    expect(mocks.savePrivate).toHaveBeenCalledTimes(1);
  });

  it('selects the first changed file when the deployed snapshot opened an unchanged file', async () => {
    const compose = { path: 'compose.yaml', role: 'compose', changed: false };
    const env = { path: 'app.env', role: 'environment', changed: true };
    mocks.savePrivate
      .mockResolvedValueOnce({ data: [{ ...compose, content: 'services: {}' }, env] })
      .mockResolvedValueOnce({ data: [compose, { ...env, original: 'MODE=test', content: null }] });
    stackSnapshot('StackApplied', 'Host', { fileSnapshot: 'Compare' });
    expect(await screen.findByTestId('monaco-editor')).toHaveTextContent('services: {}');
    fireEvent.click(screen.getByRole('radio', { name: 'Changes' }));
    expect(await screen.findByTestId('diff-original')).toHaveTextContent('MODE=test');
    expect(screen.queryByText('compose.yaml')).toBeNull();
    expect(mocks.savePrivate.mock.calls[1][0].data.path).toBe('app.env');
    expect(screen.queryByRole('button', { name: 'Configuration' })).toBeNull();
    expect(screen.getByText('Previous configuration is unavailable.')).toBeVisible();
  });

  it('opens a rollback on the recorded comparison and distinguishes removal from an empty file', async () => {
    mocks.savePrivate.mockResolvedValue({
      data: [{ path: 'app.env', role: 'environment', changed: true, original: 'MODE=test', content: null }],
    });
    stackSnapshot('StackRollback', 'Host', { fileSnapshot: 'Compare' });
    expect(await screen.findByTestId('diff-original')).toHaveTextContent('MODE=test');
    fireEvent.click(screen.getByRole('radio', { name: 'Snapshot' }));
    expect(screen.getByText('This file was removed.')).toBeVisible();
    expect(screen.queryByTestId('monaco-editor')).toBeNull();
    expect(screen.queryByText('Changed')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Configuration' }));
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('updateBehavior: Notify');
    fireEvent.click(screen.getByRole('radio', { name: 'Changes' }));
    expect(screen.getByText('Previous configuration is unavailable.')).toBeVisible();
    expect(await screen.findByTestId('diff-original')).toHaveTextContent('MODE=test');
    expect(screen.queryByTestId('monaco-editor')).toBeNull();
    expect(screen.queryByText('Changed')).toBeNull();
  });

  it('switches from unchanged Git configuration to the attachment diff', async () => {
    mocks.savePrivate.mockResolvedValue({
      data: [{ path: '.env', role: 'environment', changed: true, original: 'APP=one', content: 'APP=two' }],
    });
    stackSnapshot('StackApplied', 'Git', {
      fileSnapshot: 'Compare',
      previousSpec: { $type: 'Git', updateBehavior: 'Notify' },
    });
    fireEvent.click(await screen.findByRole('button', { name: 'Configuration' }));
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('updateBehavior: Notify');
    fireEvent.click(screen.getByRole('radio', { name: 'Changes' }));
    expect(await screen.findByTestId('diff-original')).toHaveTextContent('APP=one');
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('APP=two');
    expect(screen.queryByRole('button', { name: 'Configuration' })).toBeNull();
    expect(screen.queryByText('Changed')).toBeNull();
    expect(mocks.savePrivate.mock.calls[1][0].data.path).toBe('.env');
  });

  it('cancels a pending private file read when switching to configuration', async () => {
    const compose = { path: 'compose.yaml', role: 'compose', changed: false };
    const env = { path: '.env', role: 'environment', changed: false };
    mocks.savePrivate
      .mockResolvedValueOnce({ data: [{ ...compose, content: 'services: {}' }, env] })
      .mockImplementationOnce(() => new Promise(() => {}));
    stackSnapshot('StackApplied', 'Host', { fileSnapshot: 'Snapshot' });
    fireEvent.click(await screen.findByRole('button', { name: '.env' }));
    expect(screen.queryByText('services: {}')).toBeNull();
    expect(mocks.savePrivate).toHaveBeenCalledTimes(2);
    const { data, params } = mocks.savePrivate.mock.calls[1][0];
    expect(data.path).toBe('.env');
    fireEvent.click(screen.getByRole('button', { name: 'Configuration' }));
    expect(params.signal.aborted).toBe(true);
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('updateBehavior: Notify');
    expect(mocks.savePrivate).toHaveBeenCalledTimes(2);
  });

  it('retains the attempted configuration and failure when file access is denied', async () => {
    mocks.savePrivate.mockRejectedValue(new Error('Forbidden'));
    stackSnapshot('StackApplied', 'Host', { fileSnapshot: 'Snapshot' }, true);
    expect(await screen.findByText('Private files are unavailable.')).toBeVisible();
    expect(screen.getByText('Attempted configuration')).toBeVisible();
    expect(screen.getByText('Port conflict')).toBeVisible();
  });

  it('does not request live files for an older Host activity', () => {
    stackSnapshot('StackApplied', 'Host', {});
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('updateBehavior: Notify');
    expect(mocks.savePrivate).not.toHaveBeenCalled();
  });

  function stackUpdate(
    source: string,
    previous: object,
    next: object,
    description = '',
    hostFileSave?: object,
    hasFileChanges = false,
  ) {
    const snapshot = (spec: object, actor: string, text: string) => ({
      id: 'stack',
      name: 'test',
      description: text,
      stackSource: source,
      driftPolicy: {},
      stackRelease: {
        spec: { $type: source, ...spec },
        createdByActorId: actor,
        source: null,
        ...(actor === 'editor' && hostFileSave && { hostFileSave }),
        ...(actor === 'editor' && hasFileChanges && { hasFileChanges }),
      },
    });
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Stack',
      platformId: 'platform',
      eventType: 'StackUpdated',
      info: {
        $type: 'StackUpdated',
        oldStack: snapshot(previous, 'creator', ''),
        newStack: snapshot(next, 'editor', description),
      },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
  }

  it.each(['Host', 'Git', 'WebEditor'])(
    'compares saved %s registry and Auto Update settings without actor noise',
    (source) => {
      stackUpdate(
        source,
        { ...(source === 'Host' && { registryId: null }), updateBehavior: 'Disabled' },
        { registryId: 'docker-hub', updateBehavior: 'Notify' },
      );
      if (source === 'Host') expect(screen.getByTestId('diff-original')).toHaveTextContent('registryId: null');
      else expect(screen.getByTestId('diff-original')).not.toHaveTextContent('registryId:');
      expect(screen.getByTestId('diff-original')).toHaveTextContent('updateBehavior: Disabled');
      expect(screen.getByTestId('diff-modified')).toHaveTextContent('registryId: docker-hub');
      expect(screen.getByTestId('diff-modified')).toHaveTextContent('updateBehavior: Notify');
      expect(screen.getByTestId('monaco-diff')).not.toHaveTextContent('createdByActorId');
    },
  );

  it('explains an attachment settings change without attempting to open a nonexistent text diff', () => {
    const stack = { name: 'app', stackSource: 'Git', stackRelease: { spec: { $type: 'Git' } } };
    const newStack = { ...stack, stackRelease: { ...stack.stackRelease, attachmentSettingsChanged: true } };
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Stack',
      eventType: 'StackUpdated',
      info: { $type: 'StackUpdated', oldStack: stack, newStack },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('Attachments were updated without changing their text.')).toBeVisible();
    expect(screen.queryByTestId('monaco-diff')).toBeNull();
    expect(mocks.savePrivate).not.toHaveBeenCalled();
  });

  it('keeps a platform move visible without unrelated release metadata', () => {
    const stack = (platformId: string) => ({
      name: 'app',
      stackSource: 'Git',
      stackRelease: { platformId, spec: { $type: 'Git' } },
    });
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Stack',
      eventType: 'StackUpdated',
      info: { $type: 'StackUpdated', oldStack: stack('edge'), newStack: stack('local') },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByTestId('diff-original')).toHaveTextContent('platformId: edge');
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('platformId: local');
  });

  it('opens the exact saved Host file diff and loads another path on demand', async () => {
    const compose = { path: 'compose.yaml', role: 'compose', changed: true };
    const env = { path: '.env', role: 'project', changed: true };
    mocks.savePrivate.mockImplementation(({ data }) =>
      Promise.resolve({
        data:
          data.path === '.env'
            ? [compose, { ...env, original: 'VERSION=1', content: 'VERSION=2' }]
            : [{ ...compose, original: '# before', content: '# after' }, env],
      }),
    );
    stackUpdate('Host', {}, {}, '', { saved: 2, hasDiff: true });
    expect(await screen.findByTestId('diff-original')).toHaveTextContent('# before');
    expect(screen.getByText('2 files changed')).toBeVisible();
    expect(screen.queryByText('Changed')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Configuration' })).toBeNull();
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('# after');
    expect(mocks.savePrivate).toHaveBeenCalledWith(
      expect.objectContaining({
        stackId: mocks.activity.resourceId,
        data: { stackSource: 'Host', platformId: 'platform', activityId: mocks.activity.id, path: undefined },
      }),
    );
    fireEvent.click(screen.getByRole('button', { name: '.env' }));
    expect(await screen.findByTestId('diff-original')).toHaveTextContent('VERSION=1');
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('VERSION=2');
    expect(screen.getByText('2 files changed')).toBeVisible();
    expect(screen.queryByText('Host files saved')).toBeNull();
  });

  it.each(['WebEditor', 'Git', 'Host'])('separates changed %s files from actual settings', async (source) => {
    const file =
      source === 'WebEditor' ? { path: 'compose.yml', role: 'compose' } : { path: '.env', role: 'environment' };
    mocks.savePrivate.mockResolvedValue({
      data: [
        { ...file, changed: true, original: '# first', content: '# second' },
        { path: 'unchanged.json', role: 'config', changed: false },
      ],
    });
    stackUpdate(
      source,
      { fileSetId: 'old', updateBehavior: 'Disabled' },
      { fileSetId: 'new', updateBehavior: 'Notify' },
      '',
      source === 'Host' ? { saved: 1, hasDiff: true } : undefined,
      source !== 'Host',
    );
    expect(await screen.findByTestId('diff-original')).toHaveTextContent('# first');
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('# second');
    expect(mocks.savePrivate).toHaveBeenCalledWith(
      expect.objectContaining({
        data: { stackSource: source, platformId: 'platform', activityId: mocks.activity.id, path: undefined },
      }),
    );
    expect(screen.getByText('1 file changed')).toBeVisible();
    expect(screen.queryByText('Changed')).toBeNull();
    expect(screen.queryByRole('button', { name: 'unchanged.json' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Configuration' }));
    expect(screen.getByText('1 file changed')).toBeVisible();
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('Notify');
    expect(screen.getByTestId('monaco-diff')).not.toHaveTextContent(/fileSetId|hasFileChanges|# second/);
    fireEvent.click(screen.getByRole('button', { name: file.path }));
    expect(await screen.findByTestId('diff-original')).toHaveTextContent('# first');
  });

  it('keeps a failed settings update visible alongside saved Host files', async () => {
    mocks.savePrivate.mockResolvedValue({
      data: [{ path: 'compose.yaml', role: 'compose', changed: true, original: '# first', content: '# second' }],
    });
    stackUpdate('Host', {}, {}, '', { saved: 1, hasDiff: true, settingsFailed: true });
    expect(await screen.findByTestId('diff-modified')).toHaveTextContent('# second');
    expect(screen.getByText('Not saved')).toBeVisible();
  });

  it('distinguishes confirmed Host writes from a failed link', async () => {
    mocks.savePrivate.mockResolvedValue({
      data: [{ path: 'app.json', role: 'config', changed: true, original: null, content: '{}' }],
    });
    stackUpdate('Host', {}, {}, '', { saved: 1, hasDiff: true, linkFailed: true });
    expect(await screen.findByTestId('diff-modified')).toHaveTextContent('{}');
    expect(screen.getByText('Saved on the host but not linked to this Stack')).toBeVisible();
    expect(screen.queryByText('Not saved')).toBeNull();
  });

  it('shows only a file tab for a config deletion and preserves an empty file', async () => {
    mocks.savePrivate.mockResolvedValue({
      data: [{ path: 'app.json', role: 'config', changed: true, original: '{}', content: null }],
    });
    stackUpdate('WebEditor', { fileSetId: 'old' }, {}, '', undefined, true);
    expect(await screen.findByTestId('diff-original')).toHaveTextContent('{}');
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('""');
    expect(screen.queryByRole('button', { name: 'Configuration' })).toBeNull();
  });

  it('still shows settings when private changes cannot be opened', async () => {
    mocks.savePrivate.mockResolvedValue({ data: [] });
    stackUpdate('Git', { fileSetId: 'old' }, { fileSetId: 'new' }, 'changed settings', undefined, true);
    expect(await screen.findByText('Private file changes are unavailable.')).toBeVisible();
    expect(screen.queryByText(/files? changed$/)).toBeNull();
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('changed settings');
    expect(screen.queryByRole('group', { name: 'Project files' })).toBeNull();
  });

  it('keeps the count when access to private file changes is denied', async () => {
    mocks.savePrivate.mockRejectedValue(new Error('Forbidden'));
    stackUpdate('Host', {}, {}, '', { saved: 1, hasDiff: true });
    expect(await screen.findByText('Host files saved')).toBeVisible();
    expect(screen.queryByTestId('monaco-diff')).toBeNull();
  });

  it('shows Host file save counts without an empty settings diff', () => {
    stackUpdate('Host', {}, {}, '', { saved: 2, unsaved: 1, uncertain: 3 });
    expect(screen.getByText('Host files saved')).toBeVisible();
    expect(screen.getByText('2')).toBeVisible();
    expect(screen.getByText('Unsaved')).toBeVisible();
    expect(screen.getByText('Unconfirmed')).toBeVisible();
    expect(screen.queryByTestId('monaco-diff')).toBeNull();
  });

  it('shows changed settings when the saved Host file was already identical', () => {
    stackUpdate('Host', {}, {}, 'Changed description', { saved: 1, hasDiff: false });
    expect(screen.getByText('Host files saved')).toBeVisible();
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('Changed description');
    expect(mocks.savePrivate).not.toHaveBeenCalled();
  });

  it('explains a Host event without recorded differences', () => {
    stackUpdate('Host', {}, {});
    expect(screen.getByText(/no details about which Host settings changed/)).toBeVisible();
    expect(screen.queryByTestId('monaco-diff')).toBeNull();
  });

  it('still shows metadata changes when the Host spec only records the source type', () => {
    stackUpdate('Host', {}, {}, 'Updated description');
    expect(screen.getByTestId('diff-modified')).toHaveTextContent('Updated description');
  });

  it.each([
    ['DashboardCreated', 'Initial configuration', 'Visibility · Private'],
    ['DashboardDeleted', 'Deleted configuration', 'Visibility at deletion · Private'],
  ] as const)('shows a configuration snapshot when available for %s', (eventType, title, summary) => {
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Dashboard',
      eventType,
      info: { $type: eventType, visibility: 'Private' },
    } as ActivityView;
    const { unmount } = renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText(summary)).toBeVisible();
    expect(screen.queryByTestId('monaco-editor')).not.toBeInTheDocument();
    unmount();

    mocks.activity.info = {
      $type: eventType,
      visibility: 'Private',
      configuration: { name: 'Operations', configuration: { rangeMinutes: 60 } },
    };
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText(summary)).toBeVisible();
    expect(screen.getByRole('heading', { name: title })).toBeVisible();
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('rangeMinutes: 60');
  });

  it('renders the saved dashboard configuration diff', () => {
    const previousConfiguration = { name: 'Operations', configuration: { rangeMinutes: 60 } };
    const configuration = { name: 'Operations', configuration: { rangeMinutes: 360 } };
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Dashboard',
      eventType: 'DashboardUpdated',
      info: { $type: 'DashboardUpdated', changes: ['Chart range'], previousConfiguration, configuration },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByTestId('diff-original')).toHaveTextContent(JSON.stringify(previousConfiguration));
    expect(screen.getByTestId('diff-modified')).toHaveTextContent(JSON.stringify(configuration));
  });

  it.each(['Deployment', 'Stack'] as const)(
    'shows the action and reason for a rejected %s operation',
    (resourceType) => {
      const eventType = `${resourceType}OperationRejected`;
      const reason = 'This container shares its cgroup namespace with the host (CgroupnsMode).';
      mocks.activity = {
        ...mocks.activity,
        resourceType,
        eventType,
        status: 'Failure',
        info: { $type: eventType, action: 'Start', reason },
      } as ActivityView;
      renderCitadel(<TaskSheet type="Activity" />);
      expect(screen.getByText('Requested command:').parentElement).toHaveTextContent('Requested command: Start');
      expect(screen.getByText(reason).closest('.bg-status-danger-subtle')).not.toBeNull();
      expect(screen.queryByTitle('Click to expand')).toBeNull();
    },
  );

  it('shows the requested command and failure for a failed Swarm Service operation', () => {
    const reason = 'Blocked by platform protections. The Service mounts the Docker socket.';
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'SwarmService',
      eventType: 'SwarmServiceOperationFailed',
      status: 'Failure',
      info: {
        $type: 'SwarmServiceOperationFailed',
        kind: 'ForceUpdate',
        operationId: '98e6956e-fce7-4565-9541-e8c61366ec94',
        reason,
        warnings: ['Set a memory ceiling.'],
        notices: ['Citadel will leave no-new-privileges unchanged.'],
      },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('Requested command:').parentElement).toHaveTextContent('Requested command: Force Update');
    expect(screen.getByText(reason).closest('.bg-status-danger-subtle')).not.toBeNull();
    expect(screen.getByText('Set a memory ceiling.').closest('.bg-status-warning-subtle')).not.toBeNull();
    expect(
      screen.getByText('Citadel will leave no-new-privileges unchanged.').closest('.bg-status-info-subtle'),
    ).not.toBeNull();
  });

  it('shows Swarm Service completion warnings and notices with their own severity', () => {
    const warning = 'Service runs without a memory limit.';
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'SwarmService',
      eventType: 'SwarmServiceScaled',
      status: 'Success',
      info: {
        $type: 'SwarmServiceScaled',
        operationId: '98e6956e-fce7-4565-9541-e8c61366ec94',
        replicas: 3,
        warnings: [warning],
        notices: ['Citadel will leave no-new-privileges unchanged.'],
      },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('Replicas:').parentElement).toHaveTextContent('Replicas: 3');
    expect(screen.getByText(warning).closest('.bg-status-warning-subtle')).not.toBeNull();
    expect(
      screen.getByText('Citadel will leave no-new-privileges unchanged.').closest('.bg-status-info-subtle'),
    ).not.toBeNull();
  });

  it.each([
    ['Deployment', 'DeploymentPolicyEvaluated'],
    ['Stack', 'StackPolicyEvaluated'],
  ] as const)('shows the saved %s outcome and each remedy in Activity details', (resourceType, eventType) => {
    const findings = ['Use a private cgroup namespace.', 'Enable no-new-privileges.'];
    mocks.activity = {
      ...mocks.activity,
      resourceType,
      eventType,
      info: {
        $type: eventType,
        action: 'Restart',
        outcome: 'Command completed',
        operation_id: '98e6956e-fce7-4565-9541-e8c61366ec94',
        revision: 1,
        findings,
      },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('Requested command:').parentElement).toHaveTextContent('Requested command: Restart');
    expect(screen.getByText('Outcome:').parentElement).toHaveTextContent('Outcome: Command completed');
    for (const remedy of findings) {
      expect(screen.getByText(remedy).closest('.bg-status-warning-subtle')).not.toBeNull();
    }
  });

  it.each(['Stack', 'Deployment', 'SwarmService'] as const)('shows runtime findings for a %s', (resourceType) => {
    const eventType = `${resourceType}RuntimeFindingsChanged` as const;
    const findings = ['counter — Set a memory limit.', 'redis — Enable no-new-privileges.'];
    mocks.activity = {
      ...mocks.activity,
      resourceType,
      eventType,
      status: 'Warning',
      info: { $type: eventType, revision: 8, findings, truncated: true },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('Policy revision:').parentElement).toHaveTextContent('Policy revision: 8');
    const alert = screen.getByText('Runtime findings · 2+').closest('.bg-status-warning-subtle');
    expect(alert).toBeVisible();
    expect(alert?.querySelectorAll('li')).toHaveLength(2);
    for (const message of findings) {
      const [service, reason] = message.split(' — ');
      expect(alert).toContainElement(screen.getByText(service));
      expect(alert).toContainElement(screen.getByText(reason));
    }
    expect(alert).toContainElement(screen.getByText('Additional findings were omitted.'));
    expect(screen.queryByText('Activity details')).not.toBeInTheDocument();
  });

  it('shows Deployment-specific fixes once and preserves other instructions', () => {
    const findings = [
      'No-new-privileges is off. Enable Prevent privilege escalation under Config → Security, then redeploy.',
      'This container shares its cgroup namespace with the host. Select Private under Config → Security, then redeploy.',
      'Select Redeploy to apply the enforced memory limit.',
    ];
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Deployment',
      eventType: 'DeploymentRuntimeFindingsChanged',
      status: 'Warning',
      info: { $type: 'DeploymentRuntimeFindingsChanged', revision: 8, findings, truncated: false },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('Prevent privilege escalation').parentElement).toHaveTextContent(
      'Enable Prevent privilege escalation.',
    );
    expect(screen.getByText('Cgroup namespace').parentElement).toHaveTextContent('Set Cgroup namespace to Private.');
    expect(screen.getByText('Config → Advanced → Security')).toBeVisible();
    expect(screen.queryByText('Redeploy to apply these changes.')).not.toBeInTheDocument();
    expect(screen.getByText(findings[2])).toBeVisible();
    expect(screen.queryByText('security_opt')).not.toBeInTheDocument();
  });

  it('explains when a runtime check clears the previous findings', () => {
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Stack',
      eventType: 'StackRuntimeFindingsChanged',
      info: { $type: 'StackRuntimeFindingsChanged', revision: 9, findings: [], truncated: false },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('The runtime check found no policy violations.')).toBeVisible();
  });

  it('compares the recorded platform protections before and after a mode change', () => {
    const previous = {
      mode: 'Evaluate',
      protections: ['Privileged', 'EngineControlMount'],
      restrictLimits: false,
      maxMemoryBytes: null,
      maxNanoCpus: null,
    };
    const policy = { ...previous, mode: 'Enforced' };
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Platform',
      eventType: 'PlatformProtectionsChanged',
      info: { $type: 'PlatformProtectionsChanged', previous, policy },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(JSON.parse(screen.getByTestId('diff-original').textContent!)).toEqual(previous);
    expect(JSON.parse(screen.getByTestId('diff-modified').textContent!)).toEqual(policy);
    expect(screen.queryByTestId('monaco-editor')).not.toBeInTheDocument();
  });

  it('shows the summary for dashboard edits without snapshots', () => {
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Dashboard',
      eventType: 'DashboardUpdated',
      info: { $type: 'DashboardUpdated', changes: ['Layout', 'Widgets'] },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('Changed · Layout, Widgets')).toBeVisible();
    expect(screen.queryByTestId('monaco-diff')).not.toBeInTheDocument();
  });

  it.each([UserDateDisplay.Relative, UserDateDisplay.Exact])(
    'uses %s dates in activity sheets and exposes the exact timestamp',
    async (dateDisplay) => {
      const createdAt = new Date(Date.now() - 2 * 24 * 60 * 60 * 1000).toISOString();
      mocks.activity = { ...mocks.activity, createdAt };
      mocks.preferences = { ...mocks.preferences, dateDisplay };
      renderCitadel(<TaskSheet type="Activity" />);
      const exact = formatDateTime(createdAt, 'UTC', UserDateTimeFormat.TwentyFourHour);
      const time = screen.getByRole('dialog').querySelector('time');
      expect(time).toHaveTextContent(dateDisplay === UserDateDisplay.Relative ? '2 days ago' : exact);
      expect(time).toHaveAttribute('datetime', createdAt);
      expect(time).toHaveAttribute('title', exact);
    },
  );

  it('renders a Service Account rename as a concise message instead of Monaco', () => {
    renderCitadel(<TaskSheet type="Activity" />);

    expect(screen.getByText('old-runner').parentElement).toHaveTextContent(
      'Service Account renamed from old-runner to build-runner.',
    );
    expect(screen.getByText('build-runner', { selector: 'b' })).toBeVisible();
    expect(screen.queryByTestId('monaco-editor')).not.toBeInTheDocument();
    expect(screen.queryByTestId('monaco-diff')).not.toBeInTheDocument();
  });

  it.each([
    ['Deployment', 'Deployment renamed from old-name to new-name.'],
    ['Stack', 'Stack renamed from old-name to new-name.'],
    ['User', 'User renamed from old-name to new-name.'],
    ['Team', 'Team renamed from old-name to new-name.'],
    ['Role', 'Role renamed from old-name to new-name.'],
    ['Script', 'Script renamed from old-name to new-name.'],
  ] as const)('renders a %s rename as a concise message', (resourceType, expected) => {
    mocks.activity = {
      ...mocks.activity,
      resourceType,
      eventType: `${resourceType}Renamed`,
      info: {
        $type: `${resourceType}Renamed`,
        oldName: 'old-name',
        newName: 'new-name',
      },
    } as ActivityView;

    renderCitadel(<TaskSheet type="Activity" />);

    expect(screen.getByText('old-name').parentElement).toHaveTextContent(expected);
    expect(screen.queryByTestId('monaco-editor')).not.toBeInTheDocument();
    expect(screen.queryByTestId('monaco-diff')).not.toBeInTheDocument();
  });

  it.each([
    ['ScriptWebhookReceived', 'Script'],
    ['BackupPolicyWebhookReceived', 'BackupPolicy'],
  ] as const)('shows delivery details for %s', (eventType, resourceType) => {
    mocks.activity = {
      ...mocks.activity,
      resourceType,
      eventType,
      status: 'Warning',
      info: {
        $type: eventType,
        requestId: 'webhook-request',
        authType: 'generic',
        execution: 'run',
        status: 'noop',
        reason: 'Automated operations require an active license entitlement.',
      },
    } as ActivityView;

    renderCitadel(<TaskSheet type="Activity" />);

    expect(screen.getByText('Webhook details')).toBeVisible();
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent(
      'Automated operations require an active license entitlement.',
    );
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('webhook-request');
  });

  it('shows the backup run, trigger, duration and failure details', () => {
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'BackupPolicy',
      eventType: 'BackupRunCompleted',
      status: 'Failure',
      info: {
        $type: 'BackupRunCompleted',
        runId: '019ffb55-f35e-7178-91f2-281696860dca',
        trigger: 'Schedule',
        status: 'Failed',
        durationMs: 1250,
        errorMessage: 'Backup repository unavailable.',
      },
    } as ActivityView;

    renderCitadel(<TaskSheet type="Activity" />);

    expect(screen.getByText('019ffb55-f35e-7178-91f2-281696860dca')).toBeVisible();
    expect(screen.getByText('Schedule')).toBeVisible();
    expect(screen.getByText('1250 ms')).toBeVisible();
    expect(screen.getByText('Backup repository unavailable.')).toBeVisible();
    expect(screen.queryByTestId('monaco-editor')).not.toBeInTheDocument();
  });
});

describe('Stack activity container IDs', () => {
  it.each(['StackApplied', 'StackRollback'] as const)('hides missing IDs and displays captured IDs for %s', (type) => {
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Stack',
      eventType: type,
      status: 'Success',
      info:
        type === 'StackApplied'
          ? { $type: type, stack: null, result: { containerIds: null } }
          : { $type: type, oldStack: null, newStack: null, result: { containerIds: null } },
    } as ActivityView;
    const { unmount } = renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.queryByText(/^Container IDs?$/)).not.toBeInTheDocument();
    mocks.activity = {
      ...mocks.activity,
      info:
        type === 'StackApplied'
          ? { $type: type, stack: null, result: { containerIds: ['docker-web', 'docker-worker'] } }
          : { $type: type, oldStack: null, newStack: null, result: { containerIds: ['docker-web', 'docker-worker'] } },
    };
    unmount();
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('Container IDs')).toBeVisible();
    expect(screen.getByText('docker-web')).toBeVisible();
    expect(screen.getByText('docker-worker')).toBeVisible();
  });
});

describe('Stack activity admission messages', () => {
  it('shows the requested command and the observation when recovery cannot confirm completion', () => {
    const reason = 'Recovery observed Healthy. Command completion was not confirmed.';
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Stack',
      eventType: 'StackOperationUnconfirmed',
      status: 'Warning',
      info: { $type: 'StackOperationUnconfirmed', action: 'Restart', reason },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('Restart')).toBeVisible();
    expect(screen.getByText(reason)).toBeVisible();
  });

  it.each(['StackApplied', 'StackRollback'] as const)(
    'shows %s findings as warnings and notices as information',
    (type) => {
      const result = {
        containerIds: null,
        message: 'Stack deployment completed.',
        warnings: ['web — Set a memory ceiling.', 'redis — Enable no-new-privileges.'],
        notices: ['Citadel will leave no-new-privileges unchanged.'],
      };
      mocks.activity = {
        ...mocks.activity,
        resourceType: 'Stack',
        eventType: type,
        status: 'Warning',
        info:
          type === 'StackApplied'
            ? { $type: type, stack: null, result }
            : { $type: type, oldStack: null, newStack: null, result },
      } as ActivityView;
      renderCitadel(<TaskSheet type="Activity" />);
      const alert = screen.getByText('Policy findings · 2').closest('.bg-status-warning-subtle');
      expect(alert).toBeVisible();
      for (const message of result.warnings) {
        const [service, reason] = message.split(' — ');
        expect(alert).toContainElement(screen.getByText(service));
        expect(alert).toContainElement(screen.getByText(reason));
      }
      expect(
        screen.getByText('Citadel will leave no-new-privileges unchanged.').closest('.bg-status-info-subtle'),
      ).not.toBeNull();
      expect(screen.queryByText('Stack deployment completed.')).not.toBeInTheDocument();
    },
  );
});

describe('Workflow run activity', () => {
  const initial = mocks.activity;
  beforeEach(() => {
    mocks.activity = initial;
    mocks.workflowRuns.mockReset().mockReturnValue({ isSuccess: true, data: { data: [] } });
  });

  it.each(['WorkflowRunSucceeded', 'WorkflowRunFailed', 'WorkflowRunCancelled', 'WorkflowRunUnconfirmed'] as const)(
    'links %s to the exact run beside the activity copy action',
    (type) => {
      mocks.activity = {
        ...mocks.activity,
        resourceType: 'Workflow',
        eventType: type,
        info: { $type: type, runId: 'target-run', revision: 3 },
      } as ActivityView;
      renderCitadel(<TaskSheet type="Activity" />);
      const link = screen.getByRole('link', { name: 'View workflow run' });
      expect(link).toHaveAttribute('href', '/workflows?run=target-run');
      expect(link.parentElement).toBe(screen.getByRole('button', { name: 'Copy activity link' }).parentElement);
      expect(screen.queryByText(/Revision/)).toBeNull();
      expect(screen.getByText(/Run details are unavailable/)).toBeVisible();
      expect(mocks.workflowRuns).toHaveBeenCalledWith({ query: { runId: 'target-run' } });
    },
  );

  function openRun(status: string, details: object) {
    const type = 'WorkflowRun' + status;
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Workflow',
      eventType: type,
      info: { $type: type, runId: 'target-run', revision: 3 },
    } as ActivityView;
    mocks.workflowRuns.mockReturnValue({
      isSuccess: true,
      data: {
        data: [
          { id: 'another-run', status: 'Failed', reason: 'Unrelated failure' },
          { id: 'target-run', status, ...details },
        ],
      },
    });
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.queryByText(/Revision|Unrelated failure/)).toBeNull();
  }

  it('lists every failed step in one banner without repeating the run reason', () => {
    openRun('Failed', {
      reason: 'Script exited with code 1.',
      definition: { nodes: [{ kind: 'Script' }, { kind: 'Deployment' }, { kind: 'Delay' }] },
      steps: [
        { id: 'check', status: 'Failed', reason: 'Script exited with code 1.' },
        { id: 'deploy', status: 'Failed', reason: 'Port 80 is already in use.' },
        { id: 'delay', status: 'Skipped', reason: 'Skipped after failure.' },
      ],
    });
    expect(screen.getByText('Run errors')).toBeVisible();
    const errors = screen.getAllByRole('listitem');
    expect(errors).toHaveLength(2);
    expect(errors[0]).toHaveTextContent('Step 1 · Run Script — Script exited with code 1.');
    expect(errors[1]).toHaveTextContent('Step 2 · Apply Deployment — Port 80 is already in use.');
    expect(screen.queryByText('Skipped after failure.')).toBeNull();
  });

  it('uses the recorded run failure when individual steps are unavailable', () => {
    openRun('Failed', { failedStep: 'Health', reason: 'Health check timed out.' });
    expect(screen.getByRole('listitem')).toHaveTextContent('Check health — Health check timed out.');
  });

  it('distinguishes uncertain outcomes from known failures', () => {
    openRun('Unconfirmed', {
      steps: [{ id: 'publish', status: 'Unconfirmed', reason: 'Check the original operation.' }],
    });
    expect(screen.getByText('Unconfirmed outcome')).toBeVisible();
    expect(screen.getByRole('listitem')).toHaveTextContent('Check the original operation.');
  });

  it.each(['Cancelled', 'Succeeded'])('summarizes the %s run', (status) => {
    openRun(status, {
      trigger: 'Event',
      startedAt: '2026-09-10T01:00:00Z',
      finishedAt: '2026-09-10T01:00:04Z',
      steps: [{ status: 'Succeeded' }, { status: status === 'Cancelled' ? 'Cancelled' : 'Succeeded' }],
    });
    expect(screen.getByText(/Script event/)).toHaveTextContent(
      'Script event · ' + (status === 'Cancelled' ? 1 : 2) + ' of 2 steps completed · 4s',
    );
  });
});

describe('Failed stack activity context', () => {
  it.each(['StackApplied', 'StackRollback'] as const)('shows the attempted configuration and error for %s', (type) => {
    const snapshot = {
      id: 'stack',
      name: 'web-stack',
      stackSource: 'WebEditor',
      stackRelease: { spec: { composeFile: 'services: web' } },
    };
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Stack',
      eventType: type,
      status: 'Failure',
      info:
        type === 'StackApplied'
          ? { $type: type, stack: snapshot, result: { message: 'Docker: port 8080 is already allocated' } }
          : {
              $type: type,
              oldStack: null,
              newStack: snapshot,
              result: { message: 'Docker: port 8080 is already allocated' },
            },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(
      screen.getByText(type === 'StackApplied' ? 'Attempted configuration' : 'Attempted rollback configuration'),
    ).toBeVisible();
    expect(screen.getByTestId('monaco-editor')).toHaveTextContent('services: web');
    expect(screen.getByText('Docker: port 8080 is already allocated')).toBeVisible();
    expect(screen.queryByText('Applied configuration')).not.toBeInTheDocument();
  });
  it('opens the exact build operation in place and shows the recorded failure', async () => {
    const runId = '019ffb55-f35e-7178-91f2-281696860db1';
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Build',
      eventType: 'BuildRunFailed',
      status: 'Failure',
      info: {
        $type: 'BuildRunFailed',
        runId,
        trigger: 'Workflow',
        status: 'Interrupted',
        durationMs: 1250,
        exitCode: 1,
        errorMessage: 'The worker stopped.',
      },
    } as ActivityView;
    const inspect = vi.fn();
    const item = { id: runId, kind: 'Build', resourceId: mocks.activity.resourceId };
    mocks.operations.mockReturnValue({ items: [item] });
    const { user } = renderCitadel(
      <Operations.Provider value={{ inspect, start: vi.fn(), track: vi.fn() }}>
        <TaskSheet type="Activity" />
      </Operations.Provider>,
    );
    expect(mocks.operations).toHaveBeenCalledWith({ query: { id: runId, pageSize: 1 } });
    expect(screen.getByText('The worker stopped.')).toBeVisible();
    expect(screen.getByText('Interrupted')).toBeVisible();
    expect(screen.getByText('1.3s')).toBeVisible();
    expect(screen.queryByText(new RegExp(runId))).toBeNull();
    await user.click(screen.getByRole('button', { name: 'View operation' }));
    expect(inspect).toHaveBeenCalledWith(item);
    mocks.operations.mockReset();
  });

  it.each([[], [{ id: 'run', kind: 'Build', resourceId: 'other-project' }]])(
    'hides an unavailable or mismatched build operation (%#)',
    (...items) => {
      mocks.activity = {
        ...mocks.activity,
        resourceType: 'Build',
        eventType: 'BuildRunSucceeded',
        status: 'Success',
        info: {
          $type: 'BuildRunSucceeded',
          runId: 'run',
          trigger: 'Manual',
          exitCode: 0,
          imageDigest: 'sha256:example',
        },
      } as ActivityView;
      mocks.operations.mockReturnValue({ items });
      renderCitadel(
        <Operations.Provider value={{ inspect: vi.fn(), start: vi.fn(), track: vi.fn() }}>
          <TaskSheet type="Activity" />
        </Operations.Provider>,
      );
      expect(screen.getByText('sha256:example')).toBeVisible();
      expect(screen.getByText('0')).toBeVisible();
      expect(screen.queryByRole('button', { name: 'View operation' })).toBeNull();
      mocks.operations.mockReset();
    },
  );

  it('places the linked operation beside the copy action in the activity title row', async () => {
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Stack',
      eventType: 'StackApplied',
      status: 'Failure',
      info: { $type: 'StackApplied', stack: null, result: { message: 'Stack deployment failed.' } },
    } as ActivityView;
    const inspect = vi.fn();
    const { user } = renderCitadel(
      <Operations.Provider value={{ inspect, start: vi.fn(), track: vi.fn() }}>
        <TaskSheet type="Activity" />
      </Operations.Provider>,
    );
    const copy = screen.getByRole('button', { name: 'Copy activity link' });
    const view = screen.getByRole('button', { name: 'View operation' });
    expect(copy.parentElement).toBe(view.parentElement);
    expect(view.querySelector('svg')).toBeInTheDocument();
    await user.click(view);
    expect(inspect).toHaveBeenCalledWith({ id: 'stack-run', activityId: mocks.activity.id });
  });

  it('does not render a null configuration for an older failure', () => {
    mocks.activity = {
      ...mocks.activity,
      eventType: 'StackApplied',
      status: 'Failure',
      info: { $type: 'StackApplied', stack: null, result: { message: 'Stack deployment failed.' } },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.queryByTestId('monaco-editor')).not.toBeInTheDocument();
    expect(screen.getByText('Stack deployment failed.')).toBeVisible();
  });

  it.each([false, true])('shows configuration and MFA before/after values (MFA-only: %s)', (mfaOnly) => {
    const previousConfiguration = { passwordMinimumLength: 12 };
    const configuration = { passwordMinimumLength: mfaOnly ? 12 : 20 };
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Instance',
      eventType: 'InstanceConfigurationUpdated',
      status: 'Success',
      info: {
        $type: 'InstanceConfigurationUpdated',
        previousConfiguration,
        configuration,
        previousMfaPolicy: 'Optional',
        mfaPolicy: 'RequiredForAllUsers',
      },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(JSON.parse(screen.getByTestId('diff-original').textContent!)).toEqual({
      configuration: previousConfiguration,
      mfaPolicy: 'Optional',
    });
    expect(JSON.parse(screen.getByTestId('diff-modified').textContent!)).toEqual({
      configuration,
      mfaPolicy: 'RequiredForAllUsers',
    });
    expect(screen.queryByTestId('monaco-editor')).not.toBeInTheDocument();
  });

  it('does not present a blocked SOPS removal as a version change', () => {
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Instance',
      eventType: 'InstanceToolChanged',
      status: 'Failure',
      info: {
        $type: 'InstanceToolChanged',
        action: 'Remove',
        tool: 'SOPS',
        previousVersion: '3.13.3',
        version: null,
        outcome: 'A Stack is using SOPS.',
      },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText('Previous version · 3.13.3')).toBeVisible();
    expect(screen.getByText('A Stack is using SOPS.')).toBeVisible();
    expect(screen.queryByText(/3.13.3 →/)).not.toBeInTheDocument();
  });

  it.each([
    ['Requested', null, 'Core restart requested. Waiting for startup to complete.'],
    ['Completed', '2026-11-11T17:18:11.94325+00:00', 'Core restarted successfully.'],
    ['Completed', null, 'Core restarted successfully.'],
  ])('shows compact restart details for %s (%s)', (phase, completedAt, message) => {
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Instance',
      eventType: 'InstanceRestarted',
      status: phase === 'Completed' ? 'Success' : 'Information',
      info: { $type: 'InstanceRestarted', phase, completedAt },
    } as ActivityView;
    renderCitadel(<TaskSheet type="Activity" />);
    expect(screen.getByText(message, { exact: false })).toBeVisible();
    expect(screen.queryByTestId('monaco-editor')).not.toBeInTheDocument();
    expect(screen.queryByTestId('monaco-diff')).not.toBeInTheDocument();
    if (completedAt) {
      const time = screen.getByText(message, { exact: false }).querySelector('time');
      expect(time).toHaveAttribute('datetime', new Date(completedAt).toISOString());
    }
  });
});
