import {
  DashboardVisibility,
  PermissionLevel,
  PlatformType,
  ResourceType,
  SpecificPermission,
} from '@/api/generated/api.types';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MemoryRouter } from 'react-router';
import { ResourceOverridesField } from './resource-overrides-field';

const platforms = [
  { id: 'docker', name: 'Standalone', type: PlatformType.Docker },
  { id: 'swarm', name: 'Swarm', type: PlatformType.DockerSwarm },
];
vi.mock('@/lib/context/app-context', () => ({ usePlatformInventory: () => ({ platforms }) }));
vi.mock('@/features/license/use-license-entitlements', () => ({
  useLicenseEntitlements: () => ({ hasCapability: () => true }),
}));
vi.mock('@/lib/hooks', () => ({
  useRead: (query: string) => ({
    data: {
      data:
        query === 'getPermissionMatrix'
          ? {
              Platform: {
                label: 'Platform',
                maximumLevel: PermissionLevel.Execute,
                specificPermissionLabels: { ManageHostStackFiles: 'Manage Host Stack files' },
                specificPermissions: {
                  ManageNodeAgents: PermissionLevel.Execute,
                  ManageHostStackFiles: PermissionLevel.Read,
                  Inspect: PermissionLevel.Read,
                },
              },
              Dashboard: { label: 'Dashboard', maximumLevel: PermissionLevel.Write, specificPermissions: {} },
            }
          : query === 'listDashboards'
            ? {
                dashboards: [
                  { id: 'board', name: 'Operations', visibility: DashboardVisibility.Restricted },
                  { id: 'private', name: 'Personal notes', visibility: DashboardVisibility.Private },
                ],
              }
            : { platforms },
    },
    isLoading: false,
  }),
}));

it('keeps dashboard grants when editing overrides and only offers shareable boards', async () => {
  const user = userEvent.setup();
  const onChange = vi.fn();
  const grant = {
    resourceType: ResourceType.Dashboard,
    resourceId: 'board',
    resourceName: 'Operations',
    permissionLevel: PermissionLevel.Write,
    specificPermissions: null,
  };
  render(
    <MemoryRouter>
      <ResourceOverridesField value={[grant]} onChange={onChange} />
    </MemoryRouter>,
  );
  const row = within(screen.getByText('Operations').closest('tr')!);
  expect(row.getByRole('link', { name: 'Operations' })).toHaveAttribute('href', '/dashboards/board');
  await user.click(row.getByRole('button', { name: 'Edit override' }));
  const dialog = within(screen.getByRole('dialog'));
  expect(dialog.getByText('Operations')).toBeVisible();
  expect(dialog.queryByText('Personal notes')).toBeNull();
  await user.click(dialog.getByRole('button', { name: 'Apply to form' }));
  expect(onChange).toHaveBeenCalledWith([grant]);
});
vi.mock('@/components/custom/common', () => ({ SelectField: () => null }));
vi.mock('@/components/ui/multi-select', () => ({
  MultiSelect: ({ options, defaultValue }: { options: { value: string; label: string }[]; defaultValue: string[] }) => (
    <div>
      <span data-testid="labels">{options.map((option) => option.label).join(',')}</span>
      <span data-testid="options">{options.map((option) => option.value).join(',')}</span>
      <span data-testid="selected">{defaultValue.join(',')}</span>
    </div>
  ),
}));

it.each([PermissionLevel.Read, PermissionLevel.Execute])(
  'offers Host Stack files on Standalone (%s) and node management on Swarm platform overrides',
  async (level) => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <MemoryRouter>
        <ResourceOverridesField
          value={platforms.map((platform) => ({
            resourceType: ResourceType.Platform,
            resourceId: platform.id,
            resourceName: platform.name,
            permissionLevel: platform.type === PlatformType.Docker ? level : PermissionLevel.Execute,
            specificPermissions: [
              SpecificPermission.ManageNodeAgents,
              SpecificPermission.ManageHostStackFiles,
              SpecificPermission.Inspect,
            ],
          }))}
          onChange={onChange}
        />
      </MemoryRouter>,
    );
    const checkRows = (scope: ReturnType<typeof within> | typeof screen) => {
      const standalone = within(scope.getByRole('link', { name: 'Standalone' }).closest('tr')!);
      const swarm = within(scope.getByRole('link', { name: 'Swarm' }).closest('tr')!);
      expect(standalone.getByTestId('labels')).toHaveTextContent('Manage Host Stack files');
      for (const field of ['options', 'selected']) {
        expect(standalone.getByTestId(field)).not.toHaveTextContent('ManageNodeAgents');
        expect(standalone.getByTestId(field)).toHaveTextContent('ManageHostStackFiles');
        expect(swarm.getByTestId(field)).not.toHaveTextContent('ManageHostStackFiles');
        expect(standalone.getByTestId(field)).toHaveTextContent('Inspect');
        expect(swarm.getByTestId(field)).toHaveTextContent('ManageNodeAgents');
      }
    };
    checkRows(screen);
    await user.click(screen.getByRole('button', { name: /Grant Access/ }));
    checkRows(within(screen.getByRole('dialog')));
    await user.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(onChange).not.toHaveBeenCalled();
  },
);

it('keeps compatible capabilities and filtered grants, and removes only the grant set to None', async () => {
  const user = userEvent.setup();
  const onChange = vi.fn();
  const grants = platforms.map((platform) => ({
    resourceType: ResourceType.Platform,
    resourceId: platform.id,
    resourceName: platform.name,
    permissionLevel: PermissionLevel.Execute,
    specificPermissions:
      platform.type === PlatformType.Docker
        ? [SpecificPermission.ManageHostStackFiles]
        : [SpecificPermission.ManageNodeAgents, SpecificPermission.Inspect],
  }));
  render(
    <MemoryRouter>
      <ResourceOverridesField value={grants} onChange={onChange} />
    </MemoryRouter>,
  );
  await user.click(screen.getByRole('button', { name: /Grant Access/ }));
  const dialog = within(screen.getByRole('dialog'));
  const search = dialog.getByRole('searchbox');
  await user.type(search, 'SWARM');
  await waitFor(() => expect(dialog.queryByText('Standalone')).toBeNull());
  expect(dialog.getByText('2 resources selected')).toBeVisible();
  await user.click(dialog.getByRole('combobox', { name: 'Access level for Swarm' }));
  await user.click(screen.getByRole('option', { name: 'Read' }));
  expect(dialog.getByTestId('selected')).toHaveTextContent(/^Inspect$/);
  await user.clear(search);
  await dialog.findByText('Standalone');
  await user.click(dialog.getByRole('combobox', { name: 'Access level for Standalone' }));
  await user.click(screen.getByRole('option', { name: 'None' }));
  expect(dialog.getByText('1 resource selected')).toBeVisible();
  expect(onChange).not.toHaveBeenCalled();
  await user.click(dialog.getByRole('button', { name: 'Apply to form' }));
  expect(onChange).toHaveBeenCalledWith([
    { ...grants[1], permissionLevel: PermissionLevel.Read, specificPermissions: [SpecificPermission.Inspect] },
  ]);
});
