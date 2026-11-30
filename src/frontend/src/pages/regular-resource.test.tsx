import { screen, waitFor, within } from '@testing-library/react';
import { useLocation, useNavigate } from 'react-router';
import { RegularResourceView } from './regular-resource';
import type { RegularResourceComponents } from './types';
import { renderCitadel } from '@/test/render-citadel';
import { DataTable } from '@/components/ui/data-table';
import { useSelectedResources } from '@/lib/atoms';
import { RealtimeContext } from '@/lib/context/realtime-context';

type Item = { id: string; name: string; status: string; update: boolean };
const rows: Item[] = [
  { id: 'one', name: 'api-one', status: 'Healthy', update: true },
  { id: 'two', name: 'api-two', status: 'Stopped', update: false },
  { id: 'three', name: 'worker', status: 'Healthy', update: false },
];

const Table = ({ items }: { items: Item[] }) => {
  const [, setSelected] = useSelectedResources<Item>('Deployment');
  return (
    <DataTable
      data={items}
      isLoading={false}
      onSelectionChange={setSelected}
      columns={[
        {
          id: 'select',
          cell: ({ row }) => (
            <input
              type="checkbox"
              aria-label={`Select ${row.original.name}`}
              checked={row.getIsSelected()}
              onChange={row.getToggleSelectedHandler()}
            />
          ),
        },
        { accessorKey: 'name', header: 'Name' },
      ]}
    />
  );
};
const GroupActions = ({ items }: { items: Item[] }) => {
  const [selected] = useSelectedResources<Item>('Deployment');
  return (
    <output aria-label="Selection">
      {selected.length} of {items.length}
    </output>
  );
};
const Location = () => {
  const location = useLocation();
  const navigate = useNavigate();
  return (
    <>
      <output aria-label="Location">{location.search}</output>
      <button onClick={() => navigate(-1)}>Back</button>
    </>
  );
};
const components: RegularResourceComponents<Item> = {
  header: { showSearch: true, showAdd: false },
  Content: Table,
  GroupActions,
  useData: () => ({ items: rows, isLoading: false, capabilities: undefined }),
  filterItems: (items, search) => items.filter((item) => item.name.includes(search)),
};
const View = ({ config = components }: { config?: RegularResourceComponents<Item> }) => (
  <>
    <RegularResourceView Components={config} type="Deployment" showTaskSheet={false} />
    <Location />
  </>
);
describe('Resource list filters', () => {
  it('ignores retired overview parameters and does not render overview cards', () => {
    renderCitadel(<View />, { route: '/deployments?overview=stopped' });
    expect(screen.getByText('api-one')).toBeVisible();
    expect(screen.getByText('api-two')).toBeVisible();
    expect(screen.getByText('worker')).toBeVisible();
    expect(screen.queryByRole('region', { name: 'Deployment overview' })).not.toBeInTheDocument();
  });

  it('keeps search and group action counts consistent without overview cards', async () => {
    const { user } = renderCitadel(<View />);
    await user.click(screen.getByRole('checkbox', { name: 'Select worker' }));
    expect(screen.getByLabelText('Selection')).toHaveTextContent('1 of 3');
    await user.type(screen.getByPlaceholderText('Search deployments…'), 'api');
    await waitFor(() => expect(screen.queryByText('worker')).not.toBeInTheDocument());
    expect(screen.getByText('api-one')).toBeVisible();
    expect(screen.getByText('api-two')).toBeVisible();
    expect(screen.getByLabelText('Selection')).toHaveTextContent('0 of 2');
  });
});

describe('resource read failures', () => {
  it.each([
    [403, 'Access denied'],
    [404, 'We couldn’t find the page'],
    [500, 'Couldn’t load this page'],
    [503, 'Unable to load this resource'],
  ] as const)('shows a retryable failure instead of an empty table for HTTP %s', async (status, message) => {
    const refetch = vi.fn();
    const { user } = renderCitadel(
      <View
        config={{
          ...components,
          useData: () => ({ items: [], capabilities: undefined, isLoading: false, error: { status }, refetch }),
        }}
      />,
    );
    expect(screen.getByRole('alert')).toHaveTextContent(message);
    if (status === 500) expect(screen.getByRole('img', { name: 'Error 500' })).toBeVisible();
    if (status === 503) expect(screen.queryByRole('link', { name: 'Go to homepage' })).not.toBeInTheDocument();
    expect(screen.queryByRole('table')).not.toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Deployment overview' })).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Retry' }));
    expect(refetch).toHaveBeenCalledOnce();
  });

  const maintenance = { status: 503, error: { type: 'maintenance', detail: 'New work is temporarily unavailable.' } };

  it('shows the maintenance detail when an update blocks the page', () => {
    renderCitadel(
      <View
        config={{
          ...components,
          useData: () => ({
            items: [],
            capabilities: undefined,
            isLoading: false,
            error: maintenance,
            refetch: vi.fn(),
          }),
        }}
      />,
    );
    expect(screen.getByRole('heading', { name: 'Update maintenance' })).toBeVisible();
    expect(screen.getByRole('alert')).toHaveTextContent(maintenance.error.detail);
    expect(screen.getByRole('link', { name: 'Go to homepage' })).toHaveAttribute('href', '/');
    expect(screen.getByRole('button', { name: 'Retry' })).toBeVisible();
  });

  it.each([new TypeError('Failed to fetch'), { status: 500 }, maintenance])(
    'keeps cached rows visible and retries after %j',
    async (error) => {
      const refetch = vi.fn();
      const config = {
        ...components,
        useData: () => ({
          items: rows,
          capabilities: undefined,
          isLoading: false,
          error,
          refetch,
        }),
      };
      const { user, rerender } = renderCitadel(<View config={config} />);
      expect(screen.getByText('api-one')).toBeVisible();
      expect(screen.getByRole('alert')).toHaveTextContent('It may be out of date');
      expect(screen.queryByRole('link', { name: 'Go to homepage' })).not.toBeInTheDocument();
      await user.click(screen.getByRole('button', { name: 'Retry' }));
      expect(refetch).toHaveBeenCalledOnce();
      rerender(<View />);
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      expect(screen.getByText('api-one')).toBeVisible();
    },
  );
});

it('does not show cached inventory after access is revoked', () => {
  renderCitadel(
    <View
      config={{
        ...components,
        useData: () => ({ items: rows, capabilities: undefined, isLoading: false, error: { status: 403 } }),
      }}
    />,
  );
  expect(screen.getByRole('alert')).toHaveTextContent('You do not have permission');
  expect(screen.queryByText('api-one')).not.toBeInTheDocument();
});

describe('resource list empty states', () => {
  const emptyList = (canWrite: boolean): RegularResourceComponents<Item> => ({
    ...components,
    header: {
      showSearch: true,
      showAdd: true,
      AddDialog: ({ open }) => (open ? <div role="dialog" aria-label="Add deployment" /> : null),
    },
    useData: () => ({ items: [], isLoading: false, capabilities: { canWrite } as never }),
  });
  const emptyState = () => screen.getByText(/^No deployments/).closest<HTMLElement>('[data-slot="empty-state"]')!;

  it('explains an empty list and offers the page Add action', async () => {
    const { user } = renderCitadel(<View config={emptyList(true)} />);
    expect(screen.getByText('No deployments yet')).toBeVisible();
    expect(within(emptyState()).getByText('Get started by adding the first one.')).toBeVisible();
    await user.click(within(emptyState()).getByRole('button', { name: 'Add Deployment' }));
    expect(screen.getByRole('dialog', { name: 'Add deployment' })).toBeInTheDocument();
  });

  it('explains missing write access instead of offering Add', () => {
    renderCitadel(<View config={emptyList(false)} />);
    expect(within(emptyState()).getByText(/You need write access to add deployments/)).toBeVisible();
    expect(within(emptyState()).queryByRole('button')).not.toBeInTheDocument();
  });

  it('uses resource-specific wording only when the list is not filtered', async () => {
    const config: RegularResourceComponents<Item> = {
      ...components,
      header: { showSearch: true, showAdd: false },
      emptyState: { title: 'No deployments found', description: 'The Swarm manager returned no deployments.' },
      useData: () => ({ items: [], isLoading: false, capabilities: undefined }),
    };
    const { user } = renderCitadel(<View config={config} />);
    expect(screen.getByText('No deployments found')).toBeVisible();
    expect(screen.getByText('The Swarm manager returned no deployments.')).toBeVisible();
    await user.type(screen.getByPlaceholderText('Search deployments…'), 'api');
    expect(await screen.findByText('No deployments match your search or filters')).toBeVisible();
    expect(within(emptyState()).getByRole('button', { name: 'Clear filters' })).toBeVisible();
  });

  it('clears the search and URL filters from a filtered empty list', async () => {
    const config = { ...components, header: { showSearch: true, showAdd: false, activeFilterParams: ['health'] } };
    const { user } = renderCitadel(<View config={config} />, { route: '/deployments?health=Failed&keep=yes' });
    await user.type(screen.getByPlaceholderText('Search deployments…'), 'missing');
    expect(await screen.findByText('No deployments match your search or filters')).toBeVisible();

    await user.click(within(emptyState()).getByRole('button', { name: 'Clear filters' }));

    expect(await screen.findByText('worker')).toBeVisible();
    expect(screen.getByPlaceholderText('Search deployments…')).toHaveValue('');
    expect(screen.getByLabelText('Location')).toHaveTextContent('?keep=yes');
  });
});

it('shows the page empty state in card lists such as Platforms', async () => {
  const { PlatformComponents } = await import('@/features/platforms');
  const config = {
    ...PlatformComponents,
    useData: () => ({ items: [], isLoading: false, capabilities: { canWrite: true } as never }),
  } as unknown as RegularResourceComponents<never>;
  const realtime = { liveConnectionState: 'connected', retryConnection: async () => {} } as const;
  const { user } = renderCitadel(
    <RealtimeContext.Provider value={realtime}>
      <RegularResourceView Components={config} type="Platform" showTaskSheet={false} />
    </RealtimeContext.Provider>,
  );
  const empty = (await screen.findByText('No platforms yet')).closest<HTMLElement>('[data-slot="empty-state"]')!;
  expect(within(empty).getByRole('button', { name: 'Add Platform' })).toBeVisible();
  await user.type(screen.getByPlaceholderText('Search platforms…'), 'missing');
  expect(await screen.findByText('No platforms match your search or filters')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Clear filters' })).toBeVisible();
});
