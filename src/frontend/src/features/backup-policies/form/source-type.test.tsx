import { screen, within } from '@testing-library/react';
import { BackupPolicyView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { BackupPolicyForm } from './form';

const profile = vi.hoisted(() => ({ isAdministrator: true as boolean | undefined, automatedOperations: true }));

vi.mock('@/lib/monaco', () => ({ MonacoDiff: () => null }));
vi.mock('@/features/license/use-license-entitlements', () => ({
  useLicenseEntitlements: () => ({ hasCapability: () => profile.automatedOperations }),
}));
vi.mock('@/lib/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/hooks')>()),
  useRead: (operation: string) => ({
    data:
      operation === 'getCurrentProfile' && profile.isAdministrator !== undefined
        ? { data: { authorization: { isAdministrator: profile.isAdministrator } } }
        : undefined,
    isLoading: false,
  }),
  useMutate: () => ({ mutateAsync: vi.fn() }),
  useSaveResource: () => ({ save: vi.fn(), isPending: false }),
}));

beforeEach(() => {
  profile.isAdministrator = true;
  profile.automatedOperations = true;
});

it('allows Community to schedule backups while webhook activation requires Team', async () => {
  profile.automatedOperations = false;
  const { user } = renderCitadel(<BackupPolicyForm mode="add" />, { groups: { realtimeTransport: 'None' } });
  const schedule = within(document.getElementById('schedule')!);
  await user.click(schedule.getByRole('switch'));
  expect(schedule.getByRole('textbox', { name: 'Cron' })).toBeEnabled();
  expect(schedule.getByRole('combobox')).toBeEnabled();
  expect(within(document.getElementById('webhook')!).getByRole('switch')).toBeDisabled();
});

it('lets Community turn off a previously enabled webhook and keep the schedule', async () => {
  profile.automatedOperations = false;
  const resource = {
    id: 'policy',
    source: { $type: 'Deployment', deploymentId: 'deployment' },
    cron: '0 2 * * *',
    timeZone: 'UTC',
    webhook: { enabled: true, hasSecret: true },
  } as BackupPolicyView;
  const { user } = renderCitadel(<BackupPolicyForm mode="edit" resource={resource} />, {
    groups: { realtimeTransport: 'None' },
  });
  const webhook = within(document.getElementById('webhook')!).getByRole('switch');
  expect(webhook).toBeChecked();
  await user.click(webhook);
  expect(webhook).not.toBeChecked();
  expect(webhook).toBeDisabled();
  expect(within(document.getElementById('schedule')!).getByRole('switch')).toBeChecked();
});

it.each([false, undefined])(
  'hides system recovery without confirmed administrator access (%s)',
  async (isAdministrator) => {
    profile.isAdministrator = isAdministrator;
    const { user } = renderCitadel(<BackupPolicyForm mode="add" />, { groups: { realtimeTransport: 'None' } });
    const trigger = screen.getByRole('combobox', { name: 'Back up' });
    expect(trigger).toHaveTextContent('Deployment storage');
    expect(screen.queryByText('Offline recovery')).not.toBeInTheDocument();
    await user.click(trigger);
    expect(screen.queryByRole('group', { name: 'System recovery' })).not.toBeInTheDocument();
    expect(screen.queryByRole('option', { name: 'Citadel system' })).not.toBeInTheDocument();
    expect(screen.getByRole('option', { name: 'Docker volume' })).toBeVisible();
  },
);

it('groups backup choices and updates the accessible scope description when selecting a source', async () => {
  const { user } = renderCitadel(<BackupPolicyForm mode="add" />, { groups: { realtimeTransport: 'None' } });
  const trigger = screen.getByRole('combobox', { name: 'Back up' });
  expect(trigger).toHaveTextContent('Citadel system');
  expect(screen.getByText(/custom Direct Agent signing key/i)).toBeVisible();
  expect(trigger).toHaveAccessibleDescription("Back up Citadel's database and recovery keys.");

  await user.click(trigger);
  const list = screen.getByRole('listbox');
  expect(within(list).getByRole('group', { name: 'Application storage' })).toBeVisible();
  expect(within(list).getByRole('group', { name: 'Individual storage' })).toBeVisible();
  expect(within(list).getByRole('group', { name: 'System recovery' })).toBeVisible();
  expect(
    within(list)
      .getAllByRole('option')
      .map((option) => option.textContent),
  ).toEqual([
    'Deployment storage',
    'Stack storage',
    'Swarm service storage',
    'Docker volume',
    'Host file or directory',
    'Citadel system',
  ]);
  expect(within(list).queryByText(/Back up/)).not.toBeInTheDocument();
  await user.click(screen.getByRole('option', { name: 'Docker volume' }));
  expect(trigger).toHaveAccessibleDescription('Back up one named or anonymous Docker volume.');
  expect(screen.queryByText('Offline recovery')).not.toBeInTheDocument();

  await user.click(trigger);
  await user.click(screen.getByRole('option', { name: 'Host file or directory' }));
  expect(trigger).toHaveAccessibleDescription(
    'Back up a specific path on the selected host. Requires write access to the platform.',
  );
  expect(screen.getByRole('textbox', { name: 'Host path' })).toBeVisible();
});

it('replaces storage selectors with backup settings only after the first successful run', () => {
  const resource = {
    id: 'policy',
    source: { $type: 'Deployment', deploymentId: 'deployment' },
    keepLastSuccessful: 14,
    latestRun: { status: 'Failed' },
  } as BackupPolicyView;
  const view = renderCitadel(<BackupPolicyForm mode="edit" resource={resource} />, {
    groups: { realtimeTransport: 'None' },
  });
  expect(screen.getByRole('combobox', { name: 'Back up' })).toBeEnabled();
  expect(screen.getByText('Select Backup Repository')).toBeVisible();

  view.rerender(
    <BackupPolicyForm mode="edit" resource={{ ...resource, firstSuccessfulRunAt: '2026-10-13T12:00:00Z' }} />,
  );
  expect(screen.queryByRole('combobox', { name: 'Back up' })).not.toBeInTheDocument();
  expect(screen.queryByText('Select Backup Repository')).not.toBeInTheDocument();
  expect(screen.getByRole('heading', { name: 'Backup settings' })).toBeVisible();
  expect(screen.getByText('Storage preview unavailable.')).toBeVisible();
  expect(screen.getByRole('spinbutton', { name: 'Retention' })).toHaveValue(14);
});

it('lets a legacy policy switch to Live without unlocking its storage source', async () => {
  const { user } = renderCitadel(
    <BackupPolicyForm
      mode="edit"
      resource={
        {
          id: 'policy',
          source: {
            $type: 'DockerVolume',
            platformId: 'platform',
            volumeName: 'data',
            consistency: 'StopAttachedContainers',
          },
          firstSuccessfulRunAt: '2026-10-13T12:00:00Z',
          capabilities: { canRead: true, canWrite: true },
        } as BackupPolicyView
      }
    />,
    { groups: { realtimeTransport: 'None' } },
  );
  expect(screen.queryByRole('combobox', { name: 'Back up' })).not.toBeInTheDocument();
  expect(screen.queryByText('Select a volume')).not.toBeInTheDocument();
  const consistency = screen.getByRole('combobox', { name: 'Consistency' });
  expect(consistency).toBeEnabled();
  await user.click(consistency);
  expect(screen.getByRole('option', { name: /Stop attached containers/ })).toHaveAttribute('aria-disabled', 'true');
  await user.click(screen.getByRole('option', { name: /^Live/ }));
  expect(consistency).toHaveTextContent('Live');
});

it.each([
  ['Retention', 14, 1, 1000],
  ['Timeout', 1800, 60, 86400],
] as const)('allows replacing %s and enforces the API integer bounds', async (name, initial, min, max) => {
  const { user } = renderCitadel(<BackupPolicyForm mode="add" />, { groups: { realtimeTransport: 'None' } });
  const input = screen.getByRole('spinbutton', { name });
  expect(input).toHaveValue(initial);
  await user.clear(input);
  expect(input).toHaveValue(null);
  for (const value of [min - 1, min + 0.5, max + 1, min, max]) {
    await user.clear(input);
    await user.type(input, String(value));
    await user.tab();
    expect(input).toHaveValue(value);
    if (value === min || value === max) expect(input).not.toHaveAttribute('aria-invalid', 'true');
    else expect(input).toHaveAttribute('aria-invalid', 'true');
  }
});

it('switches the workload selector and preview together', async () => {
  const { user } = renderCitadel(<BackupPolicyForm mode="add" />, { groups: { realtimeTransport: 'None' } });
  for (const [source, label, hint] of [
    ['Stack storage', 'Stack', 'Select a stack to preview resolved storage.'],
    ['Deployment storage', 'Deployment', 'Select a deployment to preview resolved storage.'],
    ['Swarm service storage', 'Swarm Service', 'Select a Swarm Service to preview its task storage.'],
  ]) {
    await user.click(screen.getByRole('combobox', { name: 'Back up' }));
    await user.click(screen.getByRole('option', { name: source }));
    expect(screen.getByText('Select ' + label)).toBeVisible();
    expect(screen.getByText(hint)).toBeVisible();
  }
});
