import { fireEvent, screen } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import { TaskSheet } from './task-sheet';

const activity = vi.hoisted(() => ({
  id: 'event',
  resourceId: 'target',
  resourceName: 'example',
  eventType: '',
  resourceType: '',
  actorName: 'Operator',
  actorType: 'User',
  createdAt: '2026-08-13T12:00:00Z',
  status: 'Success',
  info: {},
}));

vi.mock('@/lib/atoms', () => ({
  useTaskSheet: () => ({
    state: { open: true, task: { kind: 'activity', payload: { id: activity.id } } },
    close: vi.fn(),
  }),
}));
vi.mock('@/lib/hooks', () => ({
  useRead: (resource: string) => ({ data: { data: resource === 'getActivity' ? activity : {} } }),
}));
vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({ title, value, readOnly }: { title: string; value: string; readOnly: boolean }) => (
    <pre data-testid="snapshot" aria-label={title} aria-readonly={readOnly}>
      {value}
    </pre>
  ),
  MonacoDiff: ({ original, modified, language }: { original: unknown; modified: unknown; language: string }) => (
    <div data-testid="changes" data-language={language}>
      <pre>{JSON.stringify(original)}</pre>
      <pre>{JSON.stringify(modified)}</pre>
    </div>
  ),
}));

function open(resourceType: string, eventType: string, info: object, status = 'Success') {
  Object.assign(activity, { resourceType, eventType, info: { $type: eventType, ...info }, status });
  renderCitadel(<TaskSheet type="Activity" />);
}

function select(name: string) {
  fireEvent.click(screen.getByRole('button', { name }));
}

describe('Recorded activity configuration', () => {
  const definition = {
    id: 'workflow',
    version: 2,
    name: 'Safe deployment',
    tagIds: ['prod'],
    nodes: [
      { kind: 'Script', scriptId: 'script' },
      { kind: 'Delay', seconds: 10 },
    ],
    positions: [
      [0, 0],
      [1, 1],
      [2, 2],
    ],
  };
  const references = [
    { kind: 'Script', id: 'script', name: 'Smoke test' },
    { kind: 'Tag', id: 'prod', name: 'Production' },
  ];
  it('compares workflow execution settings separately from metadata and uses recorded names', async () => {
    open('Workflow', 'WorkflowUpdated', {
      revision: 3,
      snapshot: {
        previous: definition,
        references,
        layoutChanged: true,
        definition: {
          ...definition,
          version: 3,
          name: 'Release',
          tagIds: [],
          nodes: [definition.nodes[0], { kind: 'Delay', seconds: 30 }],
        },
      },
    });
    const diff = await screen.findByTestId('changes');
    expect(screen.queryByText(/Revision/)).toBeNull();
    expect(diff).toHaveAttribute('data-language', 'yaml');
    expect(diff).toHaveTextContent('delay: 10');
    expect(diff).toHaveTextContent('delay: 30');
    expect(diff).toHaveTextContent('script: script # Smoke test');
    expect(diff).not.toHaveTextContent('Safe deployment');
    expect(diff).not.toHaveTextContent('at: [');
    select('Configuration');
    expect(screen.getByTestId('changes')).toHaveTextContent('Production');
    expect(screen.getByTestId('changes')).toHaveTextContent('Release');
    expect(screen.getByTestId('changes')).not.toHaveTextContent('script');
    select('workflow.yaml');
    expect(screen.getByTestId('changes')).toHaveTextContent('delay: 30');
  });

  it('opens a metadata-only diff and keeps the full workflow available', async () => {
    open('Workflow', 'WorkflowUpdated', {
      revision: 3,
      snapshot: {
        definition: { ...definition, version: 3, description: 'Run nightly' },
        previous: definition,
        references,
      },
    });
    expect(await screen.findByTestId('changes')).toHaveTextContent('Run nightly');
    expect(screen.getByTestId('changes')).not.toHaveTextContent('delay');
    select('workflow.yaml');
    expect(screen.getByTestId('snapshot')).toHaveTextContent('delay: 10');
    expect(screen.getByTestId('snapshot')).toHaveAttribute('aria-readonly', 'true');
    select('Configuration');
    expect(screen.getByTestId('changes')).toHaveTextContent('Run nightly');
  });

  it('opens the trigger and alert diff and keeps unchanged metadata available', async () => {
    open('Workflow', 'WorkflowUpdated', {
      revision: 3,
      snapshot: {
        previous: definition,
        references: [...references, { kind: 'AlertRule', id: 'rule', name: 'Notify operators' }],
        definition: {
          ...definition,
          version: 3,
          graph: [
            { condition: 'Success', id: 'step-1', needs: [] },
            { condition: 'Success', id: 'step-2', needs: ['step-1'] },
          ],
          event: { scriptId: 'source', outcome: 'Succeeded' },
          failureRuleId: 'rule',
        },
      },
    });
    expect(await screen.findByTestId('changes')).toHaveTextContent('script: source');
    expect(screen.getByTestId('changes')).toHaveTextContent('failure: rule # Notify operators');
    select('Configuration');
    expect(screen.getByTestId('snapshot')).toHaveTextContent('Production');
  });

  it('shows a layout-only edit without a diff', async () => {
    open('Workflow', 'WorkflowUpdated', {
      revision: 3,
      snapshot: {
        definition: { ...definition, version: 3, positions: [] },
        previous: definition,
        references,
        layoutChanged: true,
      },
    });
    expect(await screen.findByText(/Layout updated/)).toBeVisible();
    expect(screen.getByTestId('snapshot')).toHaveTextContent('delay: 10');
    expect(screen.queryByTestId('changes')).toBeNull();
  });

  it.each(['WorkflowCreated', 'WorkflowDeleted'])('shows recorded %s YAML and metadata', async (event) => {
    open('Workflow', event, { revision: 2, snapshot: { definition, references } });
    expect(await screen.findByTestId('snapshot')).toHaveTextContent('script: script # Smoke test');
    expect(screen.getByTestId('snapshot')).toHaveAttribute('aria-readonly', 'true');
    select('Configuration');
    expect(screen.getByTestId('snapshot')).toHaveTextContent('Safe deployment');
  });

  it('explains missing configuration without showing a revision', () => {
    open('Workflow', 'WorkflowUpdated', { revision: 2 });
    expect(screen.getByText(/saved configuration is unavailable/)).toBeVisible();
    expect(screen.queryByText(/Revision/)).toBeNull();
    expect(screen.queryByTestId('changes')).toBeNull();
  });

  it.each(['Deployment', 'SwarmService'])('compares only changed sections of a %s Apply', (resource) => {
    const env = resource === 'Deployment' ? 'environmentVariables' : 'environment';
    const previousSpec = { image: 'v1', [env]: ['APP=old'], ports: ['80'], mounts: ['data:/data'] };
    const spec = { ...previousSpec, [env]: ['APP=new'], sops: { connected: true, revision: 'r2' }, ports: [] };
    if (resource === 'Deployment') {
      open(resource, 'DeploymentApplied', { deployment: { spec }, result: { previousSpec, containerIds: ['web'] } });
    } else {
      open(resource, 'SwarmServiceApplied', { spec, previousSpec, warnings: ['Check this service'] });
      expect(screen.getByText('Check this service')).toBeVisible();
    }
    expect(screen.getByText('Applied configuration')).toBeVisible();
    const editor = screen.getByTestId('snapshot');
    expect(screen.queryByText('Changed')).toBeNull();
    expect(screen.queryByTestId('changes')).toBeNull();
    expect(editor).toHaveAttribute('aria-readonly', 'true');
    expect(editor).toHaveTextContent('image: v1');
    expect(editor).not.toHaveTextContent('APP=');
    expect(editor).not.toHaveTextContent('sops:');
    select('Environment');
    expect(screen.getByLabelText('Applied configuration')).toHaveTextContent('APP=new');
    expect(screen.getByLabelText('Applied configuration')).toHaveTextContent('connected: true');
    fireEvent.click(screen.getByRole('radio', { name: 'Changes' }));
    expect(screen.queryByText('Changed')).toBeNull();
    expect(screen.queryByLabelText('Applied configuration')).toBeNull();
    expect(screen.getByText('Changes since previous deployment')).toBeVisible();
    expect(screen.queryByTestId('snapshot')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Storage' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Configuration' })).toBeNull();
    expect(screen.getByTestId('changes')).toHaveTextContent('APP=old');
    expect(screen.getByTestId('changes')).toHaveTextContent('APP=new');
    expect(screen.getByTestId('changes')).toHaveTextContent(JSON.stringify(spec.sops));
    select('Networking');
    expect(screen.getByTestId('changes')).toHaveTextContent('80');
  });

  it('distinguishes an attempted service configuration from a successful deployment', () => {
    open(
      'SwarmService',
      'SwarmServiceOperationFailed',
      {
        kind: 'Apply',
        reason: 'Rejected service',
        spec: { image: 'unavailable' },
      },
      'Failure',
    );
    expect(screen.getByLabelText('Attempted configuration')).toHaveTextContent('unavailable');
    expect(screen.getByText('Rejected service')).toBeVisible();
    expect(screen.queryByRole('radio')).toBeNull();
  });

  it('keeps script source and recorded arguments separate from unchanged settings', () => {
    const oldScript = { code: 'console.log(1)', defaultArgsJson: '{"name":"old"}', enabled: true };
    const newScript = { ...oldScript, code: 'console.log(2)', defaultArgsJson: '{"name":"next"}' };
    open('Script', 'ScriptUpdated', { oldScript, newScript });
    expect(screen.queryByRole('button', { name: 'Configuration' })).toBeNull();
    expect(screen.getByTestId('changes')).toHaveAttribute('data-language', 'typescript');
    expect(screen.getByTestId('changes')).toHaveTextContent('console.log(1)');
    select('Arguments');
    expect(screen.getByTestId('changes')).toHaveAttribute('data-language', 'json');
    expect(screen.getByTestId('changes')).toHaveTextContent('next');
    expect(screen.getByTestId('changes')).not.toHaveTextContent('console.log');
  });

  it('shows changes to public script inputs and outputs in the configuration diff', () => {
    const oldScript = { contract: { inputs: { dryRun: 'boolean' }, outputs: {} } };
    const newScript = { contract: { inputs: {}, outputs: { count: 'number' } } };
    open('Script', 'ScriptUpdated', { oldScript, newScript });
    expect(screen.getByTestId('changes')).toHaveTextContent('dryRun');
    expect(screen.getByTestId('changes')).toHaveTextContent('count');
  });

  it('preserves distinct argument values above the safe integer range', () => {
    const oldScript = { defaultArgsJson: '{"id":9007199254740992}', enabled: true };
    const newScript = { ...oldScript, defaultArgsJson: '{"id":9007199254740993}' };
    open('Script', 'ScriptUpdated', { oldScript, newScript });
    expect(screen.queryByRole('button', { name: 'Configuration' })).toBeNull();
    expect(screen.getByTestId('changes')).toHaveTextContent('9007199254740993');
  });

  it('shows recorded file metadata without including hidden webhook values', () => {
    const service = {
      id: 'internal-id',
      name: 'api',
      spec: { configFiles: [{ path: 'app.json', target: '/app' }], webhook: { enabled: true, secret: 'hidden-value' } },
    };
    open('SwarmService', 'SwarmServiceCreated', { service });
    const editor = screen.getByLabelText('Initial configuration');
    expect(editor).not.toHaveTextContent('internal-id');
    expect(editor).not.toHaveTextContent('hidden-value');
    expect(editor).toHaveTextContent('enabled: true');
    select('Config files');
    expect(screen.getByLabelText('Initial configuration')).toHaveTextContent('app.json');
    expect(service.spec.webhook.secret).toBe('hidden-value');
  });

  it('shows removed overrides alongside role changes', () => {
    const oldUser = { roleIds: ['reader'], resourceAccesses: [{ level: 'Write' }] };
    const newUser = { roleIds: ['operator'], resourceAccesses: [] };
    open('User', 'UserUpdated', { oldUser, newUser, passwordChanged: true });
    expect(screen.getByText('Password')).toBeVisible();
    select('Roles');
    expect(screen.getByTestId('changes')).toHaveTextContent('operator');
    select('Overrides');
    expect(screen.getByTestId('changes')).toHaveTextContent('Write');
  });

  it('opens build changes first and lets operators review the recorded configuration', () => {
    const oldBuild = {
      name: 'web',
      branch: 'main',
      builderKind: 'Platform',
      timeoutSeconds: 300,
      webhook: { enabled: true, secret: 'private-value' },
    };
    open('Build', 'BuildUpdated', { oldBuild, newBuild: { ...oldBuild, timeoutSeconds: 600 } });
    expect(screen.getByTestId('changes')).toHaveTextContent('300');
    expect(screen.getByTestId('changes')).toHaveTextContent('600');
    expect(screen.getByTestId('changes')).not.toHaveTextContent('main');
    fireEvent.click(screen.getByRole('radio', { name: 'Snapshot' }));
    expect(screen.getByTestId('snapshot')).toHaveTextContent('enabled: true');
    expect(screen.getByTestId('snapshot')).not.toHaveTextContent('private-value');
    select('Runner');
    expect(screen.getByTestId('snapshot')).toHaveTextContent('timeoutSeconds: 600');
    fireEvent.click(screen.getByRole('radio', { name: 'Changes' }));
    expect(screen.getByTestId('changes')).toHaveTextContent('300');
  });

  it('keeps build webhook credentials masked across tabs', () => {
    const build = {
      name: 'image',
      branch: 'main',
      imageRepository: 'example/api',
      webhook: { enabled: true, secret: 'private-value' },
    };
    open('Build', 'BuildCreated', { build });
    const editor = () => screen.getByLabelText('Initial configuration');
    expect(editor()).toHaveTextContent('enabled: true');
    expect(editor()).not.toHaveTextContent('private-value');
    select('Source');
    expect(editor()).toHaveTextContent('main');
    select('Image');
    expect(editor()).toHaveTextContent('example/api');
  });

  it('separates changed backup inputs and schedule from unchanged settings', () => {
    const oldPolicy = { enabled: true, cron: '0 1 * * *', sourceKey: 'before' };
    const newPolicy = { ...oldPolicy, cron: '0 2 * * *', sourceKey: 'after' };
    open('BackupPolicy', 'BackupPolicyUpdated', { oldPolicy, newPolicy });
    expect(screen.queryByRole('button', { name: 'Configuration' })).toBeNull();
    select('Schedule');
    expect(screen.getByTestId('changes')).toHaveTextContent('0 2 * * *');
    select('Source');
    expect(screen.getByTestId('changes')).toHaveTextContent('before');
    expect(screen.getByTestId('changes')).toHaveTextContent('after');
  });

  it('reports an unchanged redeployment without a blank diff', () => {
    const spec = { image: 'v1', labels: { a: 'one', b: 'two' } };
    open('SwarmService', 'SwarmServiceApplied', {
      spec,
      previousSpec: { ...spec, labels: { b: 'two', a: 'one' } },
      warnings: [],
    });
    fireEvent.click(screen.getByRole('radio', { name: 'Changes' }));
    expect(screen.getByText('No configuration changes recorded.')).toBeVisible();
    expect(screen.queryByTestId('changes')).toBeNull();
    fireEvent.click(screen.getByRole('radio', { name: 'Snapshot' }));
    expect(screen.getByLabelText('Applied configuration')).toHaveTextContent('v1');
  });
});
