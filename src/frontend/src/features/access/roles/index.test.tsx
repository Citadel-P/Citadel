import { screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { PermissionLevel, ResourceType, RoleType, SpecificPermission, type RoleView } from '@/api/generated/api.types';
import { useRead } from '@/lib/hooks';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { AddRoleButton, Roles } from './index';

const stack = {
  resourceType: ResourceType.Stack,
  permissionLevel: PermissionLevel.Write,
  specificPermissions: [SpecificPermission.ResourceBindings, SpecificPermission.RevealPrivateEnvFiles],
};
const custom: RoleView = { id: 'custom', name: 'StackEditor', roleType: RoleType.Custom, permissions: [stack] };
const system: RoleView = {
  id: 'system',
  name: 'Viewer',
  roleType: RoleType.System,
  permissions: [{ ...stack, permissionLevel: PermissionLevel.Read, specificPermissions: [] }],
};
const matrix = {
  Dashboard: {
    label: 'Dashboard',
    maximumLevel: 'Write',
    specificPermissions: {},
    specificPermissionLabels: {},
  },
  Platform: {
    label: 'Platform',
    maximumLevel: 'Execute',
    specificPermissions: { ManageHostStackFiles: 'Read' },
    specificPermissionLabels: { ManageHostStackFiles: 'Manage Host Stack files' },
  },
  Stack: {
    label: 'Stack',
    maximumLevel: 'Execute',
    specificPermissions: { ResourceBindings: 'Read', RevealPrivateEnvFiles: 'Read', Apply: 'Execute' },
    specificPermissionLabels: {
      ResourceBindings: 'Resource Bindings',
      RevealPrivateEnvFiles: 'Reveal private env files',
      Apply: 'Apply',
    },
  },
};

function AccessRoles() {
  const { data, isLoading } = useRead('listRoles');
  return (
    <>
      <AddRoleButton />
      <Roles items={data?.data.roles ?? []} isLoading={isLoading} />
    </>
  );
}

function setup(enabled = true, roles = [custom, system]) {
  localStorage.setItem('access-selected-role-id', JSON.stringify(custom.id));
  const created = vi.fn();
  server.use(
    http.get('*/api/v1/license/entitlements', () =>
      HttpResponse.json({ capabilities: [{ capability: 'CustomAccessControl', enabled }] }),
    ),
    http.get('*/api/v1/roles/permissions/matrix', () => HttpResponse.json(matrix)),
    http.get('*/api/v1/roles', () => HttpResponse.json({ roles })),
    http.post('*/api/v1/roles', async ({ request }) => {
      const body = (await request.json()) as Pick<RoleView, 'name' | 'permissions'>;
      created(body);
      const role = { ...body, id: 'new', roleType: RoleType.Custom };
      roles.push(role);
      return HttpResponse.json(role);
    }),
  );
  return { ...renderCitadel(<AccessRoles />), created };
}

it('lists system roles first, alphabetizes both groups and preserves the selected custom role', async () => {
  setup(true, [custom, system, { ...custom, id: 'audit', name: 'Auditor' }, { ...system, id: 'admin', name: 'Admin' }]);
  const admin = await screen.findByRole('button', { name: /Admin/ });
  const viewer = screen.getByRole('button', { name: /Viewer/ });
  const auditor = screen.getByRole('button', { name: 'Auditor' });
  const editor = screen.getByRole('button', { name: 'StackEditor' });
  expect(admin).toAppearBefore(viewer);
  expect(viewer).toAppearBefore(auditor);
  expect(auditor).toAppearBefore(editor);
  expect(editor).toHaveAttribute('aria-pressed', 'true');
});

it('counts implicit Dashboard access for Admin and explains the private dashboard exception', async () => {
  const { user } = setup(true, [{ ...system, id: 'admin', name: 'Admin' }, system]);
  expect(await screen.findByText('2 resource types · 0 capabilities')).toBeVisible();
  await user.click(await screen.findByRole('radio', { name: /Granted 2/ }));
  expect(screen.getByRole('row', { name: /Dashboard Write/ })).toBeVisible();
  const info = screen.getByRole('button', { name: 'About Dashboard access' });
  await user.hover(info);
  expect(await screen.findByRole('tooltip')).toHaveTextContent(/Only owners can access their private dashboards/);
  await user.unhover(info);
  await user.click(screen.getByRole('button', { name: /Viewer/ }));
  expect(screen.getByRole('row', { name: /Dashboard None/ })).toBeVisible();
});

it('does not infer Dashboard access from a custom role name', async () => {
  setup(true, [{ ...custom, name: 'Admin' }]);
  expect(await screen.findByRole('combobox', { name: 'Access level for Dashboard' })).toHaveTextContent('None');
});

it('separates resource and capability counts, filters grants, and shows system permissions as read-only', async () => {
  const { user } = setup();
  expect(await screen.findByText('1 resource type · 2 capabilities')).toBeVisible();
  expect(await screen.findByRole('combobox', { name: 'Access level for Platform' })).toBeEnabled();
  await user.click(screen.getByRole('radio', { name: /Granted 1/ }));
  expect(screen.queryByText('Platform')).toBeNull();
  await user.type(screen.getByRole('searchbox'), 'Manage Host');
  expect(await screen.findByText('No matching resources or capabilities.')).toBeVisible();
  await user.click(screen.getByRole('radio', { name: /All 3/ }));
  expect(screen.getByText('Platform')).toBeVisible();
  expect(screen.queryByText('Stack')).toBeNull();
  await user.click(screen.getByRole('button', { name: /Viewer/ }));
  expect(screen.getByText('Read-only')).toBeVisible();
  expect(screen.getByText('Stack')).toBeVisible();
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Delete role' })).toBeNull();
});

it('keeps hidden grants during creation and selects the saved role', async () => {
  const { user, created } = setup();
  await screen.findByText('StackEditor', { selector: 'h2' });
  await user.click(screen.getByRole('button', { name: 'Add Role' }));
  const dialog = within(screen.getByRole('dialog'));
  await user.type(dialog.getByLabelText('Role name'), 'Test role');
  await user.click(dialog.getByRole('combobox', { name: 'Access level for Stack' }));
  await user.click(screen.getByRole('option', { name: 'Write' }));
  await user.type(dialog.getByRole('searchbox'), 'platform');
  await waitFor(() => expect(dialog.queryByText('Stack')).toBeNull());
  await user.click(dialog.getByRole('button', { name: 'Create Role' }));
  expect(await screen.findByRole('heading', { name: 'Test role' })).toBeVisible();
  expect(created).toHaveBeenCalledWith({ name: 'Test role', permissions: [{ ...stack, specificPermissions: null }] });
});

it('saves the full role when changing a filtered row and keeps other grants', async () => {
  const { user } = setup();
  const updated = vi.fn();
  server.use(
    http.patch('*/api/v1/roles/custom/permissions', async ({ request }) => {
      const body = (await request.json()) as Pick<RoleView, 'permissions'>;
      updated(body);
      return HttpResponse.json({ ...custom, ...body });
    }),
  );
  await user.type(await screen.findByRole('searchbox'), 'Manage host');
  await waitFor(() => expect(screen.queryByText('Stack')).toBeNull());
  await user.click(screen.getByRole('combobox', { name: 'Access level for Platform' }));
  await user.click(screen.getByRole('option', { name: 'Read' }));
  await waitFor(() =>
    expect(updated).toHaveBeenCalledWith({
      permissions: [stack, { resourceType: 'Platform', permissionLevel: 'Read', specificPermissions: null }],
    }),
  );
  expect(updated).toHaveBeenCalledOnce();
});

it('restores saved capabilities after a rejected automatic save', async () => {
  const { user } = setup();
  server.use(
    http.patch('*/api/v1/roles/custom/permissions', () => HttpResponse.json({ title: 'Not saved' }, { status: 400 })),
  );
  const selector = { name: 'Capabilities for Stack' };
  await user.click(await screen.findByRole('combobox', selector));
  await user.click(screen.getByRole('option', { name: /Resource Bindings/ }));
  expect(await screen.findByText(/Couldn’t save changes/)).toBeVisible();
  expect(screen.getByRole('combobox', selector)).toHaveTextContent('Resource Bindings');
});

it('keeps existing grants reducible without the license to expand access', async () => {
  const { user } = setup(false);
  expect(await screen.findByRole('combobox', { name: 'Access level for Platform' })).toBeDisabled();
  await user.click(screen.getByRole('combobox', { name: 'Access level for Stack' }));
  expect(screen.getByRole('option', { name: 'Read' })).toBeVisible();
  expect(screen.queryByRole('option', { name: 'Execute' })).toBeNull();
});
