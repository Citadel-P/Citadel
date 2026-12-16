import { ResourceForm } from './resource-form';
import { http, HttpResponse } from 'msw';
import { Link, Route, Routes } from 'react-router';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { screen, waitFor } from '@testing-library/react';
import { EditableDescription } from './resource-form-view';
import { Profiler } from 'react';
import { createQueryClient } from '@/query-client-wrapper';

const accountId = '019ffb55-f35e-7178-91f2-281696860dc7';

describe('Resource Markdown descriptions', () => {
  it('keeps links navigable without starting an edit', async () => {
    const { user } = renderCitadel(<EditableDescription value="[Runbook](https://example.com)" readOnly={false} />);
    await user.click(screen.getByRole('link', { name: 'Runbook' }));
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
    await user.keyboard('{Enter}');
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
  });

  it('keeps the draft when closing help and saves the original Markdown text', async () => {
    const onSave = vi.fn();
    const { user } = renderCitadel(<EditableDescription value="Original" readOnly={false} onSave={onSave} />);
    await user.click(screen.getByRole('button', { name: 'Edit description' }));
    const input = screen.getByRole('textbox', { name: 'Description' });
    await user.clear(input);
    await user.type(input, '**Changed**\n- First item');
    await user.click(screen.getByRole('button', { name: 'Markdown formatting help' }));
    await user.keyboard('{Escape}');
    expect(input).toHaveValue('**Changed**\n- First item');
    expect(onSave).not.toHaveBeenCalled();
    await user.click(input);
    await user.keyboard('{Control>}{Enter}{/Control}');
    expect(onSave).toHaveBeenCalledExactlyOnceWith('**Changed**\n- First item');
  });

  it('discards edits with Escape and respects read-only descriptions', async () => {
    const onSave = vi.fn();
    const { user, rerender } = renderCitadel(
      <EditableDescription value="**Original**" readOnly={false} onSave={onSave} />,
    );
    await user.click(screen.getByRole('button', { name: 'Edit description' }));
    await user.type(screen.getByRole('textbox'), ' changed{Escape}');
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
    expect(onSave).not.toHaveBeenCalled();
    rerender(<EditableDescription value="**Original**" readOnly onSave={onSave} />);
    await user.click(screen.getByText('Original'));
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Edit description' })).not.toBeInTheDocument();
  });
});

vi.hoisted(() => {
  document.queryCommandSupported = () => false;
});

vi.mock('@/features', async () => {
  const { GenericActionBarButtons } = await import('@/components/custom/action-bar');
  const { ResourceHeaderTagsEditor } = await import('@/features/tags/components');
  const Redeploy = () => <button>Redeploy</button>;
  const Stop = () => <button disabled>Stop</button>;
  const { useRef, createElement } = await import('react');
  const { ResourceFormView } = await import('./resource-form-view');
  const { useRead } = await import('@/lib/hooks');
  const { usePlatformGroup } = await import('@/features/platforms/forms/hooks/usePlatformGroup');
  const item = (id: string, name: string) => ({ id, name, description: null, capabilities: { canWrite: true } });
  const components = {
    Registry: {
      EditForm: {
        skipMetadataUpdate: true,
        Header: { Indicator: () => null, ActionButtons: () => null },
        Tabs: [],
        useData: (id: string) => {
          const { data, isLoading, error, refetch, isFetching } = useRead('getRegistryConfig', { id });
          return { item: data?.data, isLoading, error, refetch, isFetching };
        },
      },
    },
    Deployment: {
      EditForm: {
        skipMetadataUpdate: true,
        Header: {
          Indicator: () => <span>Healthy</span>,
          PrimaryAction: Redeploy,
          ActionButtons: () => <GenericActionBarButtons resource={{}} actions={[Redeploy, Stop]} />,
          Tags: () => (
            <ResourceHeaderTagsEditor
              resourceType="Deployment"
              resourceId="first"
              tags={[{ id: 'prod', name: 'Production', color: '#123456' }]}
            />
          ),
          SecondaryActions: () => <button>Duplicate</button>,
        },
        Tabs: [],
        useData: (id: string) => {
          const originalId = useRef(id);
          return { item: item(originalId.current, `Deployment ${originalId.current}`), isLoading: false };
        },
      },
    },
    Platform: {
      EditForm: {
        skipMetadataUpdate: true,
        Header: { Indicator: () => null, ActionButtons: () => null },
        Tabs: [],
        useData: (id: string) => {
          const { platform, isLoading, error, refetch, isFetching } = usePlatformGroup(id);
          return { item: platform, isLoading, error, refetch, isFetching };
        },
      },
    },
    ServiceAccount: {
      EditForm: {
        skipMetadataUpdate: true,
        supportsHeaderRename: true,
        Header: {
          canEditDescription: false,
          Indicator: () => null,
          ActionButtons: () => null,
        },
        Tabs: [],
        useData: () => ({
          item: {
            id: '019ffb55-f35e-7178-91f2-281696860dc7',
            name: 'old-account-name',
            description: null,
            status: 'Active',
            capabilities: { canWrite: true },
          },
          isLoading: false,
        }),
      },
    },
  };
  return {
    ResourceFormPages: Object.fromEntries(
      Object.entries(components).map(([type, Components]) => [
        type,
        (props: { mode: 'add' | 'edit'; type: import('@/api/types').ResourceType }) =>
          createElement(ResourceFormView, { ...props, Components: { AddForm: {}, ...Components } }),
      ]),
    ),
  };
});

vi.mock('@/components/custom/resource-tabs', () => ({ ResourceTabs: () => null }));
vi.mock('@/components/custom/task-sheet', () => ({ default: () => null }));

describe('ResourceForm header rename', () => {
  it('dispatches rename for a resource that skips generic metadata updates', async () => {
    let requestBody: unknown;
    server.use(
      http.post('http://localhost/api/v1/serviceAccounts/rename', async ({ request }) => {
        requestBody = await request.json();
        return new HttpResponse(null, { status: 204 });
      }),
    );

    const view = renderCitadel(
      <Routes>
        <Route path="/access/:type/edit/:id" element={<ResourceForm mode="edit" />} />
      </Routes>,
      { route: `/access/service-accounts/edit/${accountId}` },
    );

    await view.user.click(view.getByText('old-account-name'));
    const nameInput = view.getByPlaceholderText('Name');
    await view.user.clear(nameInput);
    await view.user.type(nameInput, 'renamed-account{Enter}');

    await waitFor(() => expect(requestBody).toEqual({ id: accountId, name: 'renamed-account' }));
  });
});

it('collapses metadata across edit pages without losing actions or a description draft', async () => {
  server.use(http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })));
  localStorage.removeItem('resource-header-open');
  const view = renderCitadel(
    <>
      <Link to="/deployments/edit/second">Next deployment</Link>
      <Routes>
        <Route path="/:type/edit/:id" element={<ResourceForm mode="edit" />} />
      </Routes>
    </>,
    { route: '/deployments/edit/first' },
  );
  const button = (name: string) => screen.getByRole('button', { name });
  expect(button('Collapse resource header')).toHaveAttribute('aria-expanded', 'true');
  const stop = button('Stop');
  await view.user.click(button('Edit description'));
  await view.user.type(screen.getByRole('textbox', { name: 'Description' }), 'My draft');
  await view.user.click(button('Collapse resource header'));
  expect(button('Expand resource header')).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('textbox', { name: 'Description' })).toBeNull();
  expect(screen.getByText('Production')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Add tag' })).toBeNull();
  expect(screen.getByText('Deployment first')).toBeVisible();
  expect(screen.getByText('Healthy')).toBeVisible();
  expect(button('Redeploy')).toBeEnabled();
  expect(screen.queryByRole('button', { name: 'Duplicate' })).toBeNull();
  await view.user.click(button('More actions'));
  expect(button('Redeploy')).toBeEnabled();
  expect(button('Duplicate')).toBeEnabled();
  expect(button('Stop')).toBe(stop);
  expect(stop).toBeDisabled();
  await view.user.tab();
  expect(button('Duplicate')).toHaveFocus();
  await view.user.keyboard('{Escape}');
  expect(button('More actions')).toHaveFocus();
  expect(button('More actions')).toHaveAttribute('aria-expanded', 'false');
  await view.user.tab();
  await view.user.keyboard('{Enter}');
  expect(screen.getByRole('textbox', { name: 'Description' })).toHaveValue('My draft');
  expect(button('Add tag')).toBeVisible();
  await view.user.click(button('Collapse resource header'));
  await view.user.click(screen.getByRole('link', { name: 'Next deployment' }));
  expect(screen.getByText('Deployment second')).toBeVisible();
  await view.user.click(button('Expand resource header'));
  expect(button('Edit description')).toBeVisible();
});

describe('ResourceForm navigation', () => {
  it('remounts data hooks when switching between resource types with different hook orders', async () => {
    server.use(
      http.get('*/api/v1/platforms/shared-id', () =>
        HttpResponse.json({ id: 'shared-id', name: 'Platform shared-id' }),
      ),
    );
    const view = renderCitadel(
      <>
        <Link to="/platforms/edit/shared-id">Open platform</Link>
        <Link to="/deployments/edit/shared-id">Open deployment</Link>
        <Routes>
          <Route path="/:type/edit/:id" element={<ResourceForm mode="edit" />} />
        </Routes>
      </>,
      { route: '/deployments/edit/shared-id', groups: { realtimeTransport: 'Disabled' } },
    );

    expect(view.getByText('Deployment shared-id')).toBeVisible();
    await view.user.click(view.getByRole('link', { name: 'Open platform' }));
    expect(await view.findByText('Platform shared-id')).toBeVisible();
    await view.user.click(view.getByRole('link', { name: 'Open deployment' }));
    expect(view.getByText('Deployment shared-id')).toBeVisible();
  });

  it('resets resource-specific hook state when opening another resource of the same type', async () => {
    const view = renderCitadel(
      <>
        <Link to="/deployments/edit/second-id">Open second deployment</Link>
        <Routes>
          <Route path="/:type/edit/:id" element={<ResourceForm mode="edit" />} />
        </Routes>
      </>,
      { route: '/deployments/edit/first-id' },
    );

    expect(view.getByText('Deployment first-id')).toBeVisible();
    await view.user.click(view.getByRole('link', { name: 'Open second deployment' }));
    expect(view.getByText('Deployment second-id')).toBeVisible();
    expect(view.queryByText('Deployment first-id')).not.toBeInTheDocument();
  });

  it.each(['first read', 'cached read'])('never commits a 404 while opening a platform with a %s', async (read) => {
    const platform = { id: 'p1', name: 'Platform one' };
    const queryClient = createQueryClient();
    if (read === 'cached read') queryClient.setQueryData(['getPlatfom', { id: platform.id }], { data: platform });
    server.use(http.get('*/api/v1/platforms/p1', () => HttpResponse.json(platform)));
    const onRender = vi.fn(() => document.querySelector('[aria-label="Error 404"]') !== null);

    renderCitadel(
      <Profiler id="platform-overview" onRender={onRender}>
        <Routes>
          <Route path="/:type/edit/:id" element={<ResourceForm mode="edit" />} />
        </Routes>
      </Profiler>,
      { route: '/platforms/edit/p1', queryClient, groups: { realtimeTransport: 'Disabled' } },
    );

    expect(await screen.findByText(platform.name)).toBeVisible();
    expect(onRender).toHaveBeenCalled();
    expect(onRender).not.toHaveReturnedWith(true);
  });
});

describe('ResourceForm failed reads', () => {
  it.each([403, 404, 503])('replaces the loader with a recoverable error for HTTP %s', async (status) => {
    server.use(
      http.get('http://localhost/api/v1/registries/failing/_cfg', () => HttpResponse.json({ status }, { status })),
    );
    const { user } = renderCitadel(
      <Routes>
        <Route path="/:type/edit/:id" element={<ResourceForm mode="edit" />} />
      </Routes>,
      { route: '/registries/edit/failing' },
    );
    expect(await screen.findByRole('alert')).toHaveTextContent(
      status === 403 ? 'Access denied' : status === 404 ? 'We couldn’t find the page' : 'Unable to load this resource',
    );
    server.use(
      http.get('http://localhost/api/v1/registries/failing/_cfg', () =>
        HttpResponse.json({ id: 'failing', name: 'Recovered registry', capabilities: { canWrite: true } }),
      ),
    );
    await user.click(screen.getByRole('button', { name: 'Retry' }));
    expect(await screen.findByText('Recovered registry')).toBeVisible();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });
});
