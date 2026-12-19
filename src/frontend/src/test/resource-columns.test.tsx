import { screen, within } from '@testing-library/react';
import {
  AutoUpdateStatus,
  RegistryKind,
  type AuthorizedRegistryView,
  type DeploymentView,
} from '@/api/generated/api.types';
import { DeploymentsTable } from '@/features/deployments/table';
import { RegistriesTable } from '@/features/registries/table';
import { StacksTable } from '@/features/stacks/table';
import { createStack } from './factories/resources';
import { renderCitadel } from './render-citadel';

vi.mock('@/lib/use-profile-date-time', () => ({ useProfileDateTimeFormatter: () => String }));

// Give each column a different order so sorting by an adjacent field cannot pass.
const rows = ['web', 'api', 'db'].map((name, i) => ({
  id: name,
  name,
  platformId: name,
  platformName: ['zulu', 'alpha', 'mike'][i],
  imageName: ['busybox', 'alpine', 'nginx'][i],
}));
const lastCheckedAt = '2026-01-01T00:00:00Z';
const deployments = rows.map(
  (row, i) =>
    ({
      ...row,
      autoUpdateState:
        i === 0
          ? null
          : {
              status: i === 1 ? AutoUpdateStatus.UpToDate : AutoUpdateStatus.UpdateAvailable,
              lastCheckedAt,
            },
    }) as DeploymentView,
);
const stacks = rows.map(({ name, platformName, imageName }, i) =>
  createStack({
    id: name,
    name,
    platformName,
    stackUpdateState: {
      $type: 'WebEditor',
      recreateStackOnNewImageState: {
        autoUpdateStates:
          i === 0
            ? []
            : [{ imageName, serviceName: name, currentDigest: 'sha256:abc', lastCheckedAt, updateAvailable: i === 2 }],
      },
    },
  }),
);
const registries = rows.map(
  ({ name }, i) =>
    ({
      id: name,
      name,
      type: [RegistryKind.GitHub, RegistryKind.DockerHub, RegistryKind.Custom][i],
      isDefault: i === 0,
      tags: i === 1 ? [] : [{ id: name, name: i === 0 ? 'alpha' : 'beta', color: '#334455' }],
    }) as AuthorizedRegistryView,
);

const deploymentTable = <DeploymentsTable items={deployments} isLoading={false} actions={{}} />;
const stackTable = <StacksTable items={stacks} isLoading={false} actions={{}} />;
const registryTable = <RegistriesTable items={registries} isLoading={false} actions={{}} />;

it.each([
  { table: deploymentTable, resource: 'deployment', column: 'Image', expected: ['api', 'web', 'db'] },
  { table: deploymentTable, resource: 'deployment', column: 'Platform', expected: ['api', 'db', 'web'] },
  { table: deploymentTable, resource: 'deployment', column: 'Update status', expected: ['web', 'db', 'api'] },
  { table: stackTable, resource: 'stack', column: 'Platform', expected: ['api', 'db', 'web'] },
  { table: stackTable, resource: 'stack', column: 'Update status', expected: ['web', 'db', 'api'] },
  { table: registryTable, resource: 'registry', column: 'Tags', expected: ['api', 'web', 'db'] },
  { table: registryTable, resource: 'registry', column: 'Provider', expected: ['db', 'api', 'web'] },
])('sorts $resource rows by $column in both directions', async ({ table, column, expected }) => {
  const { user } = renderCitadel(table);
  const names = () =>
    screen
      .getAllByRole('row')
      .slice(1)
      .map((row) => within(row).getByText(/^(web|api|db)$/).textContent);
  const header = screen.getByTitle('Sort by ' + column);
  await user.click(header);
  expect(names()).toEqual(expected);
  await user.click(header);
  expect(names()).toEqual([...expected].reverse());
});

it('keeps the default registry out of page selection and row actions', async () => {
  const { user } = renderCitadel(registryTable);
  const row = within(screen.getByText('web').closest('tr')!);
  expect(row.queryByRole('checkbox')).not.toBeInTheDocument();
  expect(row.queryByRole('button', { name: 'Open menu' })).not.toBeInTheDocument();
  const selectAll = screen.getByRole('checkbox', { name: 'Select all' });
  const checkboxes = screen.getAllByRole('checkbox', { name: 'Select Container Registry' });
  expect(checkboxes).toHaveLength(2);
  await user.click(checkboxes[0]);
  expect(selectAll).toBePartiallyChecked();
  await user.click(selectAll);
  for (const checkbox of checkboxes) expect(checkbox).toBeChecked();
  expect(screen.getAllByRole('button', { name: 'Open menu' })).toHaveLength(2);
});
