import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { useLocation } from 'react-router';
import { ResourceView } from '@/pages/resource-view';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { BackupPolicyComponents } from '.';

const cloud = {
  id: 'b2',
  name: 'Offsite',
  type: 'S3Compatible',
  status: 'Ready',
  controlState: 'Idle',
  capabilities: { canRead: true, canWrite: false, canExecute: false },
  spec: {
    $type: 'S3Compatible',
    endpoint: 'https://s3.us-east-005.backblazeb2.com',
    bucket: 'storefront',
    prefix: 'nightly',
    accessKeySecretId: 'private-id',
  },
};
const local = {
  ...cloud,
  id: 'disk',
  name: 'Archive',
  type: 'FileSystem',
  spec: { $type: 'FileSystem', location: 'Core', path: '/data/archive' },
};
const policies = ['b2', 'disk', 'b2', 'missing'].map((backupRepositoryId, index) => ({
  backupRepositoryId,
  name: 'Policy ' + index,
  id: 'p' + index,
  enabled: true,
  controlState: 'Idle',
  source: { $type: 'CitadelSystem' },
  tags: [],
}));

function Location() {
  return <output aria-label="Query">{useLocation().search}</output>;
}

function openBackups(query = '') {
  const repositories = vi.fn(() => HttpResponse.json({ repositories: [cloud, local] }));
  const readPolicies = vi.fn(() => HttpResponse.json({ policies }));
  server.use(
    http.get('*/api/v1/backupRepositories', repositories),
    http.get('*/api/v1/backupPolicies', readPolicies),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.get('*/api/v1/tags/_filter', () => HttpResponse.json({ prod: 'prod' })),
  );
  const connection = new FakeRealtimeConnection();
  const view = renderCitadel(
    <>
      <ResourceView
        type="BackupPolicy"
        Components={{ ...BackupPolicyComponents, GroupActions: undefined }}
        showTaskSheet={false}
      />
      <Location />
    </>,
    {
      route: '/backup-policies' + query,
      groups: { connectionFactory: () => connection.asRealtimeConnection(), startConnection: (c) => c.start() },
    },
  );
  return { ...view, repositories, readPolicies, connection };
}

const table = () => within(screen.getByRole('table'));

it('shares the card collection, sorts by repository name and opens the existing read-only dialog', async () => {
  const { user, repositories } = openBackups();
  await screen.findByText('Policy 0');
  const offsite = (await table().findAllByRole('button', { name: 'Offsite' }))[0];
  expect(table().getAllByRole('button', { name: 'Offsite' })).toHaveLength(2);
  expect(table().getByText('Repository unavailable')).toBeVisible();
  expect(screen.queryByText('missing')).toBeNull();
  await user.hover(offsite);
  const tip = await screen.findByRole('tooltip');
  expect(tip).toHaveTextContent('Backblaze B2');
  expect(tip).toHaveTextContent('https://s3.us-east-005.backblazeb2.com/storefront/nightly');
  expect(tip).not.toHaveTextContent('private-id');
  await user.unhover(offsite);
  await user.hover(table().getByRole('button', { name: 'Archive' }));
  expect(await screen.findByRole('tooltip')).toHaveTextContent('Core: /data/archive');
  await user.click(
    within(table().getByRole('columnheader', { name: 'Repository' })).getByRole('button', { hidden: true }),
  );
  expect(table().getAllByRole('row')[1]).toHaveTextContent('Archive');
  await user.click(table().getAllByRole('button', { name: 'Offsite' })[0]);
  const dialog = within(await screen.findByRole('dialog'));
  expect(dialog.getByRole('textbox', { name: 'Name' })).toBeDisabled();
  expect(repositories).toHaveBeenCalledOnce();
});

it('combines repositories with search and tags while keeping the cards and counts in sync', async () => {
  const { user, repositories, readPolicies } = openBackups('?tags=prod&page=4&cursor=next');
  await screen.findByText('Policy 0');
  await user.click(await screen.findByRole('button', { name: 'Repository filter' }));
  await user.click(screen.getByRole('option', { name: 'Offsite' }));
  expect(screen.getByLabelText('Query')).toHaveTextContent('?tags=prod&repository=b2');
  expect(screen.getByText('2 of 4 backup policies')).toBeVisible();
  expect(table().queryByText('Policy 1')).toBeNull();
  expect(screen.getByRole('heading', { name: 'Archive' })).toBeVisible();
  await user.click(screen.getByRole('option', { name: 'Archive' }));
  expect(table().getByText('Policy 1')).toBeVisible();
  expect(table().queryByText('Policy 3')).toBeNull();
  await user.keyboard('{Escape}');
  await user.type(screen.getByRole('searchbox'), 'archive');
  await screen.findByText('1 of 4 backup policies');
  await user.click(screen.getByRole('button', { name: 'Remove Archive repository filter' }));
  await user.click(table().getByRole('button', { name: 'Clear filters' }));
  expect(screen.getByLabelText('Query')).toBeEmptyDOMElement();
  expect(await screen.findByText('Policy 3')).toBeVisible();
  expect(readPolicies).toHaveBeenCalledTimes(2);
  expect(repositories).toHaveBeenCalledOnce();
});

it('follows renames and deletions by ID without rereading the repositories or exposing stale names', async () => {
  const { user, connection, repositories } = openBackups('?repository=b2');
  await screen.findByText('Policy 0');
  await screen.findByRole('button', { name: 'Remove Offsite repository filter' });
  await waitFor(() => expect(connection.invoke).toHaveBeenCalledWith('JoinGroup', 'backup-repositories'));
  act(() => connection.emit('BackupRepositoryInfoUpdated', { ...cloud, name: 'Remote' }, 'update'));
  expect(table().getAllByRole('button', { name: 'Remote' })).toHaveLength(2);
  expect(screen.getByRole('button', { name: 'Remove Remote repository filter' })).toBeVisible();
  act(() => connection.emit('BackupRepositoryInfoUpdated', { id: cloud.id }, 'delete'));
  expect(screen.queryByText('Remote')).toBeNull();
  expect(table().getAllByText('Repository unavailable')).toHaveLength(2);
  await user.click(screen.getByRole('button', { name: 'Remove Unavailable repository filter' }));
  expect(table().getByText('Policy 1')).toBeVisible();
  expect(repositories).toHaveBeenCalledOnce();
});

it('closes the repository and hides its name everywhere when read access is revoked', async () => {
  const { user, connection } = openBackups('?repository=b2');
  await screen.findByText('Policy 0');
  await user.click((await table().findAllByRole('button', { name: 'Offsite' }))[0]);
  expect(await screen.findByRole('dialog')).toBeVisible();
  act(() =>
    connection.emit(
      'BackupRepositoryInfoUpdated',
      {
        ...cloud,
        capabilities: { ...cloud.capabilities, canRead: false },
      },
      'update',
    ),
  );
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByText('Offsite')).toBeNull();
  expect(table().getAllByText('Repository unavailable')).toHaveLength(2);
  await user.click(screen.getByRole('button', { name: 'Remove Unavailable repository filter' }));
  await user.click(screen.getByRole('button', { name: 'Repository filter' }));
  expect(screen.queryByRole('option', { name: 'Offsite' })).toBeNull();
  expect(screen.getByRole('option', { name: 'Archive' })).toBeVisible();
});

it('remembers optional columns while keeping repository filters, selection and policy names available', async () => {
  const { user, unmount } = openBackups('?repository=b2');
  await screen.findByText('Policy 0');
  await screen.findByRole('button', { name: 'Remove Offsite repository filter' });
  const optional = ['Source', 'Repository', 'Schedule', 'Last run', 'Tags'];
  for (const name of optional) expect(table().getByRole('columnheader', { name })).toBeVisible();
  await user.click(table().getAllByRole('checkbox', { name: 'Select backup policy' })[0]);
  await user.click(screen.getByRole('button', { name: 'Columns' }));
  expect(screen.getAllByRole('menuitemcheckbox')).toHaveLength(optional.length);
  for (const name of optional) {
    await user.click(screen.getByRole('menuitemcheckbox', { name, checked: true }));
  }
  await user.keyboard('{Escape}');
  expect(table().getByRole('columnheader', { name: 'Name' })).toBeVisible();
  expect(table().getAllByRole('checkbox', { name: 'Select backup policy' })[0]).toBeChecked();
  expect(screen.getByText('2 of 4 backup policies')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Remove Offsite repository filter' }));
  expect(table().getByText('Policy 1')).toBeVisible();
  unmount();

  const reopened = openBackups();
  await screen.findByText('Policy 0');
  for (const name of optional) expect(table().queryByRole('columnheader', { name })).toBeNull();
  await reopened.user.click(screen.getByRole('button', { name: 'Columns' }));
  await reopened.user.click(screen.getByRole('menuitemcheckbox', { name: 'Repository', checked: false }));
  await reopened.user.keyboard('{Escape}');
  expect(table().getByRole('columnheader', { name: 'Repository' })).toBeVisible();
  expect(table().queryByRole('columnheader', { name: 'Tags' })).toBeNull();
});
