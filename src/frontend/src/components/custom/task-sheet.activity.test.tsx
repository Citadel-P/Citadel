import { UserDateDisplay, UserDateTimeFormat, type ActivityView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { screen } from '@testing-library/react';
import { TaskSheet } from './task-sheet';
import { formatDateTime } from '@/lib/date-time';

const mocks = vi.hoisted(() => ({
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
  useRead: (resource: string) => ({
    data: { data: resource === 'getProfilePreferences' ? mocks.preferences : mocks.activity },
    isLoading: false,
  }),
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
  });

  function stackUpdate(source: string, previous: object, next: object, description = '') {
    const snapshot = (spec: object, actor: string, text: string) => ({
      id: 'stack',
      name: 'test',
      description: text,
      stackSource: source,
      driftPolicy: {},
      stackRelease: { spec: { $type: source, ...spec }, createdByActorId: actor, source: null },
    });
    mocks.activity = {
      ...mocks.activity,
      resourceType: 'Stack',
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
