import { screen, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { PlatformConnectorType, PlatformStatus, PlatformType, type PlatformView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { PlatformHostDirectories } from './host-compose-directories';

const platform = {
  id: '019fffff-0000-7000-8000-000000000001',
  type: PlatformType.Docker,
  connectorType: PlatformConnectorType.Agent,
  status: PlatformStatus.Online,
} as PlatformView;
const url = `http://localhost/api/v1/platforms/${platform.id}/host-stack-roots`;

const input = () => screen.findByRole('textbox', { name: 'Parent directory on the Docker host' });
const approval = { id: '019fffff-0000-7000-8000-000000000022', rootId: 'apps', path: '/home/alex/my stacks' };
const root = { id: 'apps', canRender: true, canLink: true, writable: false, canEdit: false };
const empty = { roots: [], managedDirectories: [], canManageDirectories: true, requiresSecureConnection: false };
const listing = { ...empty, roots: [root], managedDirectories: [approval] };

it.each([PlatformConnectorType.Local, PlatformConnectorType.Agent, PlatformConnectorType.EdgeAgent])(
  'adds and removes a read-only directory on %s using the current platform',
  async (connectorType) => {
    let configured = false;
    const mutations: unknown[] = [];
    server.use(
      http.get(url, () => HttpResponse.json(configured ? listing : empty)),
      http.post(url, async ({ request }) => {
        mutations.push(await request.json());
        configured = !configured;
        return new HttpResponse(null, { status: 204 });
      }),
    );
    const { user } = renderCitadel(<PlatformHostDirectories platform={{ ...platform, connectorType }} />);
    const directory = await input();
    expect(screen.queryByRole('group', { name: 'Installation' })).toBeNull();
    expect(screen.queryByText(/CITADEL_STACK_HOST_ROOTS/)).toBeNull();
    const add = screen.getByRole('button', { name: 'Add directory' });
    expect(add).toBeDisabled();
    await user.type(directory, approval.path + '/');
    await user.click(add);
    expect(await screen.findByText('Read-only')).toBeVisible();
    expect(mutations).toEqual([{ action: 'Add', path: approval.path }]);
    expect(screen.getByText(/my stacks/)).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Remove directory' }));
    const dialog = within(await screen.findByRole('dialog'));
    await user.type(dialog.getByRole('textbox'), 'apps');
    await user.click(dialog.getByRole('button', { name: 'Remove directory' }));
    expect(await input()).toHaveValue('');
    expect(mutations[1]).toEqual({ action: 'Remove', id: approval.id });
  },
);

it('keeps entered paths on verification failure and clears the error when corrected', async () => {
  server.use(
    http.get(url, () => HttpResponse.json(empty)),
    http.post(url, () => HttpResponse.json({ detail: 'Directory unavailable' }, { status: 409 })),
  );
  const { user } = renderCitadel(<PlatformHostDirectories platform={platform} />);
  const field = await input();
  await user.type(field, '/opt/apps{Enter}');
  expect(await screen.findByRole('alert')).toHaveTextContent('Directory unavailable');
  expect(field).toHaveValue('/opt/apps');
  await user.clear(field);
  expect(screen.queryByRole('alert')).toBeNull();
});

it('limits HTTP to metadata and hides administrative paths and actions', async () => {
  server.use(
    http.get(url, () =>
      HttpResponse.json({
        ...listing,
        requiresSecureConnection: true,
        roots: [{ ...root, canLink: false, requiresSecureConnection: true }],
      }),
    ),
  );
  renderCitadel(<PlatformHostDirectories platform={platform} />);
  expect(await screen.findByText('apps')).toBeVisible();
  expect(screen.getByText('Connect locally or use HTTPS to link files')).toBeVisible();
  expect(screen.queryByText(/my stacks/)).toBeNull();
  expect(screen.queryByText('Add another directory')).toBeNull();
  expect(screen.queryByText(/You can link and monitor files/)).toBeNull();
});

it('does not present directory setup to a non-administrator with discovery rights', async () => {
  server.use(http.get(url, () => HttpResponse.json({ ...empty, canManageDirectories: false })));
  renderCitadel(<PlatformHostDirectories platform={platform} />);
  expect(await screen.findByText(/Ask an administrator to add/)).toBeVisible();
  expect(screen.queryByText('Add directory')).toBeNull();
});

it('shows unavailable approvals for removal without allowing removal of installed roots', async () => {
  server.use(
    http.get(url, () =>
      HttpResponse.json({ ...listing, roots: [{ ...root, id: 'installed', writable: true, canRender: false }] }),
    ),
  );
  renderCitadel(<PlatformHostDirectories platform={platform} />);
  expect(await screen.findByText('Unavailable')).toBeVisible();
  expect(screen.getByText('installed')).toBeVisible();
  expect(screen.getByText('Read/write')).toBeVisible();
  expect(screen.getByText('Files only')).toBeVisible();
  expect(screen.getAllByRole('button', { name: 'Remove directory' })).toHaveLength(1);
});

it('removes previously loaded approvals and setup after access loss', async () => {
  let allowed = true;
  server.use(
    http.get(url, () =>
      allowed ? HttpResponse.json(listing) : HttpResponse.json({ detail: 'private diagnostic' }, { status: 403 }),
    ),
  );
  const { user } = renderCitadel(<PlatformHostDirectories platform={platform} />);
  await user.click(await screen.findByText('Add another directory'));
  await user.type(await input(), '/opt/private');
  allowed = false;
  await user.click(screen.getByRole('button', { name: 'Check again' }));
  expect(await screen.findByText(/Ask an administrator/)).toBeVisible();
  expect(screen.queryByText(/my stacks/)).toBeNull();
  expect(screen.queryByText('private diagnostic')).toBeNull();
  expect(screen.queryByDisplayValue('/opt/private')).toBeNull();
  expect(screen.queryByText('Add another directory')).toBeNull();
});

it('does not request directory data from an offline Agent', () => {
  const request = vi.fn(() => HttpResponse.json([]));
  server.use(http.get(url, request));
  renderCitadel(<PlatformHostDirectories platform={{ ...platform, status: PlatformStatus.Offline }} />);
  expect(screen.getByText('Agent offline')).toBeVisible();
  expect(request).not.toHaveBeenCalled();
});
