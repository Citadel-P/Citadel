import { screen, within } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import { VolumeGroupActions } from './actions';
import { VolumeInfoActions } from './volume-info/actions';
import { BackupCoverageStatus, PlatformType, type VolumeView } from '@/api/generated/api.types';
import { VolumesTable } from './table';
import { VolumeComponents } from './index';
import { RegularResourceView } from '@/pages/regular-resource';

const data = vi.hoisted(() => ({ items: [] as VolumeView[], swarm: false }));
vi.mock('./hooks/useVolumesGroup', () => ({
  useVolumesGroup: () => ({ volumes: { volumes: data.items }, isLoading: false }),
}));

vi.mock('@/lib/context/app-context', () => ({
  usePlatformContext: () => ({
    currentPlatform: { id: 'platform', type: data.swarm ? PlatformType.DockerSwarm : PlatformType.Docker },
  }),
}));

vi.mock('./volume-browser-sheet', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./volume-browser-sheet')>()),
  VolumeBrowserSheet: () => null,
}));

const volume = (name: string, status?: BackupCoverageStatus): VolumeView => ({
  id: name,
  isSystem: false,
  capabilities: null,
  clusterVolume: null,
  contentAccessAllowed: true,
  createdAt: '2026-10-14T00:00:00Z',
  dockerNodeId: null,
  nodeHostname: null,
  isStale: false,
  staleReason: null,
  status: {},
  usageData: null,
  name,
  driver: 'local',
  mountpoint: `/data/${name}`,
  scope: 'local',
  options: {},
  labels: {},
  inUse: true,
  containers: [],
  backupCoverage: status ? { status, policyCount: 0, policies: [], canConfigure: true, reasons: [] } : undefined,
});

it('marks daemon-classified system volumes without inferring ownership from names or content access', () => {
  renderCitadel(
    <VolumesTable
      items={[
        { ...volume('core-data'), isSystem: true },
        { ...volume('postgres-data'), isSystem: true, contentAccessAllowed: false },
        volume('citadel-data'),
        { ...volume('ordinary-data'), contentAccessAllowed: false },
      ]}
      actions={{}}
      isLoading={false}
    />,
  );
  for (const name of ['core-data', 'postgres-data']) {
    expect(within(screen.getByText(name).closest('tr')!).getByLabelText('Citadel system volume')).toBeVisible();
  }
  for (const name of ['citadel-data', 'ordinary-data']) {
    expect(
      within(screen.getByText(name).closest('tr')!).queryByLabelText('Citadel system volume'),
    ).not.toBeInTheDocument();
  }
});

it('filters volume backup coverage in the shared toolbar and follows new snapshots', async () => {
  data.items = [
    volume('protected-data', BackupCoverageStatus.Protected),
    volume('unprotected-data', BackupCoverageStatus.Unprotected),
    volume('unknown-data'),
  ];
  const view = () => (
    <RegularResourceView
      type="Volume"
      Components={{ ...VolumeComponents, DropdownActions: {}, GroupActions: undefined }}
      showTaskSheet={false}
    />
  );
  const { user, rerender } = renderCitadel(view(), { route: '/platforms/platform/volumes' });
  expect(screen.getByPlaceholderText('Search volumes…')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Add Volume' })).toBeVisible();
  expect(
    within(screen.getByRole('region', { name: 'Volumes filters' })).getByRole('button', { name: 'Backup filter' }),
  ).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Backup filter' }));
  await user.click(screen.getByRole('option', { name: 'Protected' }));
  expect(screen.getByText('protected-data')).toBeVisible();
  expect(screen.queryByText('unprotected-data')).not.toBeInTheDocument();
  expect(screen.queryByText('unknown-data')).not.toBeInTheDocument();
  await user.click(screen.getByRole('option', { name: 'Coverage unavailable' }));
  await user.keyboard('{Escape}');
  expect(screen.getByText('unknown-data')).toBeVisible();

  data.items = data.items.map((item) =>
    item.name === 'protected-data' ? volume(item.name, BackupCoverageStatus.Failed) : item,
  );
  rerender(view());
  expect(screen.queryByText('protected-data')).not.toBeInTheDocument();
  expect(screen.getByText('unknown-data')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Remove Coverage unavailable backup filter' }));
  expect(screen.getByText('No volumes match your search or filters')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Remove Protected backup filter' }));
  expect(screen.getByText('protected-data')).toBeVisible();
  expect(screen.getByText('unprotected-data')).toBeVisible();
  expect(screen.getByText('unknown-data')).toBeVisible();
});

it('shows shared backup status labels and colors, including unavailable coverage', () => {
  renderCitadel(
    <VolumesTable
      items={[
        volume('scheduled-data', BackupCoverageStatus.Protected),
        volume('unscheduled-data', BackupCoverageStatus.Warning),
        volume('failed-data', BackupCoverageStatus.Failed),
        volume('unprotected-data', BackupCoverageStatus.Unprotected),
        volume('unknown-data'),
      ]}
      actions={{}}
      isLoading={false}
    />,
  );
  expect(screen.getByRole('button', { name: 'Backups for scheduled-data: All volumes protected' })).toHaveClass(
    'text-status-success',
  );
  expect(screen.getByRole('button', { name: 'Backups for unscheduled-data: Needs attention' })).toHaveClass(
    'text-status-warning',
  );
  expect(screen.getByRole('button', { name: 'Backups for failed-data: Backup failed' })).toHaveClass(
    'text-status-danger',
  );
  expect(screen.getByRole('button', { name: 'Backups for unprotected-data: Volumes unprotected' })).toHaveClass(
    'text-muted-foreground',
  );
  expect(screen.getByRole('button', { name: 'Backups for unknown-data: Coverage unavailable' })).toHaveClass(
    'text-muted-foreground',
  );
});

it('opens the shared card on hover and preserves platform, volume, node, and return location', async () => {
  const item = { ...volume('db & uploads', BackupCoverageStatus.Unprotected), dockerNodeId: 'node-a' };
  const returnTo = '/platforms/platform/volumes?search=db';
  const { user } = renderCitadel(<VolumesTable items={[item]} actions={{}} isLoading={false} />, { route: returnTo });
  await user.hover(screen.getByRole('button', { name: /Backups for db & uploads/ }));
  const card = await screen.findByRole('dialog', { name: 'Backups' });
  const link = within(card).getByRole('link', { name: 'Configure backup for db & uploads' });
  const url = new URL(link.getAttribute('href')!, 'http://localhost');
  expect(url.pathname).toBe('/backup-policies/add');
  expect(Object.fromEntries(url.searchParams)).toEqual({
    sourceType: 'DockerVolume',
    platformId: 'platform',
    volumeName: 'db & uploads',
    dockerNodeId: 'node-a',
    returnTo,
  });
});

it('updates an open card with policy and schedule details from new volume data', async () => {
  const item = volume('data', BackupCoverageStatus.Unprotected);
  const actions = {};
  const { user, rerender } = renderCitadel(<VolumesTable items={[item]} actions={actions} isLoading={false} />, {
    route: '/platforms/platform/volumes',
  });
  await user.click(screen.getByRole('button', { name: /Backups for data/ }));
  const policies = [{ id: 'policy', name: 'Daily data', enabled: true, scheduleConfigured: false, canWrite: true }];
  rerender(
    <VolumesTable
      items={[
        {
          ...item,
          backupCoverage: {
            ...item.backupCoverage!,
            status: BackupCoverageStatus.Warning,
            policyCount: 1,
            policies,
            lastSuccessfulRunAt: '2026-10-14T10:00:00Z',
          },
        },
      ]}
      actions={actions}
      isLoading={false}
    />,
  );
  const card = await screen.findByRole('dialog', { name: 'Backups' });
  expect(within(card).getByRole('link', { name: 'Daily data' })).toHaveAttribute(
    'href',
    '/backup-policies/edit/policy?returnTo=%2Fplatforms%2Fplatform%2Fvolumes',
  );
  expect(within(card).getByRole('link', { name: 'Edit schedule' })).toBeVisible();
  expect(within(card).getByText(/Most recent successful backup:/)).toBeVisible();
  expect(within(card).queryByRole('link', { name: /Configure backup/ })).not.toBeInTheDocument();
});

it('does not offer configuration when the actor cannot create policies', async () => {
  const item = volume('read-only', BackupCoverageStatus.Unprotected);
  item.backupCoverage!.canConfigure = false;
  const { user } = renderCitadel(<VolumesTable items={[item]} actions={{}} isLoading={false} />);
  await user.click(screen.getByRole('button', { name: /Backups for read-only/ }));
  expect(
    within(await screen.findByRole('dialog')).queryByRole('link', { name: /Configure backup/ }),
  ).not.toBeInTheDocument();
});

it('keeps selection separate for same-named volumes on different nodes', async () => {
  const { user } = renderCitadel(
    <VolumesTable
      items={[volume('data'), { ...volume('data'), dockerNodeId: 'worker' }]}
      actions={{}}
      isLoading={false}
    />,
  );
  const [manager, worker] = screen.getAllByRole('checkbox', { name: 'Select volume' });
  await user.click(worker);
  expect(worker).toBeChecked();
  expect(manager).not.toBeChecked();
});

it.each([null, { size: 1024, refCount: -1 }])(
  'shows unknown usage when Docker cannot establish references (%j)',
  (usageData) => {
    const item = { ...volume('data'), inUse: false, usageData };
    renderCitadel(<VolumesTable items={[item]} actions={{}} isLoading={false} />);
    expect(screen.getByRole('img', { name: /unknown/i })).toBeVisible();
    expect(screen.queryByRole('img', { name: 'Unused' })).not.toBeInTheDocument();
  },
);

it.each([
  ['unused standalone', {}, true],
  ['missing usage', { usageData: null }, false],
  ['unavailable count', { usageData: { size: 123, refCount: -1 } }, false],
  ['positive count', { usageData: { size: 123, refCount: 1 } }, false],
  ['custom driver', { contentAccessAllowed: false, driver: 'plugin' }, true],
  ['system', { isSystem: true, contentAccessAllowed: false }, false],
  ['unverified', { contentAccessAllowed: null }, false],
  ['stale', { isStale: true }, false],
  ['reported usage without container details', { inUse: true }, false],
  ['attached container', { containers: [{ id: 'stopped' }] }, false],
  ['node-specific', { dockerNodeId: 'worker' }, false],
  ['read only', { capabilities: { canExecute: false } }, false],
  ['Swarm manager', {}, false],
] as const)('uses the same deletion rules for %s in the list and details', (kind, patch, allowed) => {
  data.swarm = kind === 'Swarm manager';
  const ordinary = { ...volume('other'), inUse: false, usageData: { size: -1, refCount: 0 } };
  const selected = { ...ordinary, id: 'data', name: 'data', ...patch } as VolumeView;
  const Group = VolumeGroupActions.delete;
  const Detail = VolumeInfoActions.delete;
  try {
    renderCitadel(
      <>
        <Group resources={[ordinary, selected]} />
        <Detail resource={selected} />
      </>,
    );
    const buttons = screen.getAllByRole('button', { name: 'Delete' });
    expect(buttons).toHaveLength(2);
    for (const button of buttons) {
      if (allowed) expect(button).toBeEnabled();
      else expect(button).toBeDisabled();
    }
  } finally {
    data.swarm = false;
  }
});

it('orders volumes by the selected column and keeps unknown sizes last', async () => {
  const items = [
    { ...volume('a', BackupCoverageStatus.Protected), driver: 'zfs', usageData: { size: 10, refCount: 0 } },
    {
      ...volume('b', BackupCoverageStatus.Failed),
      scope: 'global',
      createdAt: '2026-10-12T00:00:00Z',
      usageData: { size: 2, refCount: 0 },
    },
    { ...volume('c'), driver: 'btrfs', createdAt: '2026-10-13T00:00:00Z', usageData: { size: -1, refCount: 0 } },
  ];
  const { user } = renderCitadel(<VolumesTable items={items} actions={{}} isLoading={false} />);
  const order = () => screen.getAllByRole('button', { name: 'Show volume details' }).map((button) => button.title);
  for (const [column, expected] of [
    ['Driver', ['c', 'b', 'a']],
    ['Scope', ['b', 'a', 'c']],
    ['Created', ['b', 'c', 'a']],
    ['Backup', ['b', 'a', 'c']],
    ['Size', ['b', 'a', 'c']],
    ['Size', ['a', 'b', 'c']],
  ] as const) {
    await user.click(screen.getByTitle(`Sort by ${column}`));
    expect(order(), column).toEqual(expected);
  }
});
