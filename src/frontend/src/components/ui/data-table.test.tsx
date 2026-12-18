import * as viewport from '@/hooks/use-mobile';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { StockFeatures, ColumnDef, Row } from '@tanstack/react-table';
import { canSelectPageRows, DataTable, pageSelectionState } from './data-table';
import { PageEmptyStateProvider } from './empty-state';
import { TableSelectionScope } from './table-selection';

type TestRow = {
  id: string;
  name: string;
  children?: TestRow[];
};

const columns: ColumnDef<StockFeatures, TestRow>[] = [
  {
    id: 'select',
    cell: ({ row }) => (
      <input
        type="checkbox"
        aria-label={`Select ${row.original.name}`}
        checked={row.getIsSelected()}
        onChange={(event) => row.toggleSelected(event.target.checked)}
      />
    ),
  },
  {
    accessorKey: 'name',
    cell: ({ row }) => <NameCell row={row} />,
  },
];

const NameCell = ({ row }: { row: Row<StockFeatures, TestRow> }) => (
  <div>
    {row.getCanExpand() && (
      <button type="button" onClick={row.getToggleExpandedHandler()}>
        Expand {row.original.name}
      </button>
    )}
    <span>{row.original.name}</span>
  </div>
);

it('shows initial loading without a false empty state and keeps rows visible during refresh', () => {
  const { rerender } = render(<DataTable columns={columns} data={[]} isLoading />);
  expect(screen.getByRole('status')).toHaveTextContent('Loading rows');
  expect(screen.getByRole('table')).toHaveAttribute('aria-busy', 'true');
  expect(screen.queryByText('No results.')).not.toBeInTheDocument();
  expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();

  rerender(<DataTable columns={columns} data={[{ id: 'api', name: 'API' }]} isLoading />);
  expect(screen.getByText('API')).toBeVisible();
  expect(screen.queryByRole('status')).not.toBeInTheDocument();
  expect(screen.getByRole('table')).toHaveAttribute('aria-busy', 'false');

  rerender(<DataTable columns={columns} data={[]} isLoading={false} />);
  expect(screen.getByText('No results.')).toBeVisible();
  expect(screen.queryByRole('status')).not.toBeInTheDocument();
});

it('updates selection without rendering unchanged workload cells and accepts fresh rows and columns', () => {
  const name = vi.fn(({ row }: { row: Row<StockFeatures, TestRow> }) => <NameCell row={row} />);
  const cols: typeof columns = [columns[0], { accessorKey: 'name', cell: name }];
  const api = { id: 'api', name: 'API' };
  const worker = { id: 'worker', name: 'Worker' };
  const selected = vi.fn();
  const table = (data: TestRow[], fields = cols) => (
    <DataTable memoizeRows data={data} columns={fields} isLoading={false} onSelectionChange={selected} />
  );
  const { rerender } = render(table([api, worker]));
  name.mockClear();
  fireEvent.click(screen.getByLabelText('Select API'));
  expect(screen.getByLabelText('Select API')).toBeChecked();
  expect(selected).toHaveBeenLastCalledWith([api]);
  expect(name).not.toHaveBeenCalled();
  const updated = { ...api, name: 'API v2' };
  rerender(table([updated, worker]));
  expect(name).toHaveBeenCalledTimes(1);
  expect(screen.getByLabelText('Select API v2')).toBeChecked();
  expect(selected).toHaveBeenLastCalledWith([updated]);
  rerender(
    table([updated, worker], [columns[0], { accessorKey: 'name', cell: ({ row }) => row.original.name.toUpperCase() }]),
  );
  expect(screen.getByText('WORKER')).toBeVisible();
  fireEvent.click(screen.getByLabelText('Select Worker'));
  expect(selected).toHaveBeenLastCalledWith([updated, worker]);
});

describe('DataTable nested row selection', () => {
  it('reports an individually selected child row', async () => {
    const onSelectionChange = vi.fn();
    const child = { id: 'child', name: 'Container' };

    render(
      <DataTable
        columns={columns}
        data={[{ id: 'parent', name: 'Stack', children: [child] }]}
        isLoading={false}
        getSubRows={(row) => row.children}
        onSelectionChange={onSelectionChange}
      />,
    );

    fireEvent.click(screen.getByRole('button', { name: 'Expand Stack' }));
    fireEvent.click(screen.getByRole('checkbox', { name: 'Select Container' }));

    await waitFor(() => expect(onSelectionChange).toHaveBeenLastCalledWith([child]));
  });

  it('can keep non-resource child rows out of resource selection', async () => {
    const onSelectionChange = vi.fn();
    const parent = { id: 'parent', name: 'Service', children: [{ id: 'child', name: 'Task' }] };

    render(
      <DataTable
        columns={columns}
        data={[parent]}
        isLoading={false}
        getSubRows={(row) => row.children}
        enableRowSelection={(row) => row.id === 'parent'}
        enableSubRowSelection={false}
        onSelectionChange={onSelectionChange}
      />,
    );

    fireEvent.click(screen.getByRole('checkbox', { name: 'Select Service' }));

    await waitFor(() => expect(onSelectionChange).toHaveBeenLastCalledWith([parent]));
  });
});

describe('DataTable styling', () => {
  it('reserves room for table actions before selection and keeps selected rows neutral', () => {
    render(
      <TableSelectionScope>
        <DataTable
          columns={columns}
          data={[{ id: 'api', name: 'API' }]}
          isLoading={false}
          onSelectionChange={vi.fn()}
        />
      </TableSelectionScope>,
    );
    const table = screen.getByRole('table').closest('[data-slot="data-table"]');
    expect(table).toHaveAttribute('data-table-actions');
    const checkbox = screen.getByRole('checkbox', { name: 'Select API' });
    fireEvent.click(checkbox);
    expect(checkbox.closest('tr')).toHaveAttribute('data-state', 'selected');
    expect(checkbox.closest('tr')).toHaveClass('data-[state=selected]:bg-muted/25');
    expect(table).toHaveAttribute('data-table-actions');
  });

  it('uses one typography and spacing contract for every column', () => {
    render(<DataTable columns={columns} data={[{ id: 'stack', name: 'Stack' }]} isLoading={false} />);

    const table = screen.getByRole('table');
    expect(table.closest('[data-slot="data-table"]')).not.toHaveAttribute('data-table-actions');
    expect(table.closest('[data-slot="table-container"]')).toHaveClass('rounded-lg', 'border', 'bg-sidebar');

    screen.getAllByRole('columnheader').forEach((header) => {
      expect(header).toHaveClass('h-(--table-row-height)', 'text-xs', 'font-semibold');
    });

    screen.getAllByRole('cell').forEach((cell) => {
      expect(cell).toHaveClass('h-(--table-row-height)', 'text-sm');
    });

    expect(screen.getAllByRole('row')[1]).toHaveClass('even:bg-muted/15');
  });
});

describe('DataTable saved expansion', () => {
  beforeEach(() => localStorage.clear());

  const data = [{ id: 'parent', name: 'Stack', children: [{ id: 'child', name: 'Container' }] }];
  const view = (key = 'containers-expanded:one', rows = data) => (
    <DataTable
      columns={columns}
      data={rows}
      isLoading={false}
      getSubRows={(row) => row.children}
      expansionStorageKey={key}
    />
  );

  it('restores expansion after remounting without restoring selection, and remembers collapse', () => {
    const first = render(view());
    fireEvent.click(screen.getByRole('button', { name: 'Expand Stack' }));
    fireEvent.click(screen.getByRole('checkbox', { name: 'Select Container' }));
    first.unmount();

    const second = render(view());
    expect(screen.getByText('Container')).toBeVisible();
    expect(screen.getByRole('checkbox', { name: 'Select Container' })).not.toBeChecked();
    fireEvent.click(screen.getByRole('button', { name: 'Expand Stack' }));
    second.unmount();

    render(view());
    expect(screen.queryByText('Container')).not.toBeInTheDocument();
  });

  it('preserves expansion through filtered snapshots and keeps storage keys isolated', () => {
    const { rerender } = render(view());
    fireEvent.click(screen.getByRole('button', { name: 'Expand Stack' }));
    rerender(view('containers-expanded:one', []));
    rerender(view());
    expect(screen.getByText('Container')).toBeVisible();
    rerender(view('containers-expanded:two'));
    expect(screen.queryByText('Container')).not.toBeInTheDocument();
    rerender(view('alert-rules-expanded'));
    expect(screen.queryByText('Container')).not.toBeInTheDocument();
    rerender(view());
    expect(screen.getByText('Container')).toBeVisible();
  });

  it.each(['{invalid', 'null', '[]', '"expanded"', '{"parent":"true"}'])(
    'ignores malformed stored expansion: %s',
    (stored) => {
      localStorage.setItem('containers-expanded:one', stored);
      render(view());
      expect(screen.queryByText('Container')).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole('button', { name: 'Expand Stack' }));
      expect(screen.getByText('Container')).toBeVisible();
    },
  );

  it('still expands when storage access is blocked', () => {
    const get = vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('Storage disabled');
    });
    const set = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('Storage disabled');
    });
    try {
      render(view());
      fireEvent.click(screen.getByRole('button', { name: 'Expand Stack' }));
      expect(screen.getByText('Container')).toBeVisible();
    } finally {
      get.mockRestore();
      set.mockRestore();
    }
  });
});

describe('DataTable empty state', () => {
  const nameColumn: ColumnDef<StockFeatures, TestRow>[] = [{ accessorKey: 'name' }];
  const page = { title: 'No platforms yet', action: <button type="button">Add Platform</button> };

  it('uses the page default, lets an explicit empty state win, and keeps nested tables generic', () => {
    const nested: ColumnDef<StockFeatures, TestRow>[] = [
      { id: 'nested', cell: () => <DataTable columns={nameColumn} data={[]} isLoading={false} /> },
    ];
    const { rerender } = render(
      <PageEmptyStateProvider value={page}>
        <DataTable columns={nameColumn} data={[]} isLoading={false} />
      </PageEmptyStateProvider>,
    );
    expect(screen.getByText('No platforms yet')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Add Platform' })).toBeVisible();

    rerender(
      <PageEmptyStateProvider value={page}>
        <DataTable columns={nameColumn} data={[]} isLoading={false} emptyState={{ title: 'No nodes found.' }} />
      </PageEmptyStateProvider>,
    );
    expect(screen.getByText('No nodes found.')).toBeVisible();
    expect(screen.queryByText('No platforms yet')).not.toBeInTheDocument();

    rerender(
      <PageEmptyStateProvider value={page}>
        <DataTable columns={nested} data={[{ id: 'row', name: 'row' }]} isLoading={false} />
      </PageEmptyStateProvider>,
    );
    expect(screen.getByText('No results.')).toBeVisible();
    expect(screen.queryByText('No platforms yet')).not.toBeInTheDocument();
  });
});

describe('DataTable select all', () => {
  it('leaves Select all unchecked and disabled when no row can be selected', () => {
    const selectColumns: ColumnDef<StockFeatures, TestRow>[] = [
      {
        id: 'select',
        header: ({ table }) => (
          <input
            type="checkbox"
            aria-label="Select all"
            checked={pageSelectionState(table) === true}
            disabled={!canSelectPageRows(table)}
            readOnly
          />
        ),
      },
      { accessorKey: 'name' },
    ];
    const rows = [{ id: 'system', name: 'Docker Hub' }];
    const { rerender } = render(
      <DataTable columns={selectColumns} data={rows} isLoading={false} enableRowSelection={() => false} />,
    );
    expect(screen.getByRole('checkbox', { name: 'Select all' })).not.toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Select all' })).toBeDisabled();

    rerender(<DataTable columns={selectColumns} data={rows} isLoading={false} />);
    expect(screen.getByRole('checkbox', { name: 'Select all' })).toBeEnabled();
  });
});

it('keeps selection, row actions and the right details through mobile refreshes and resizing', () => {
  const mobile = vi.spyOn(viewport, 'useIsMobile').mockReturnValue(true);
  const items = [
    { id: 'a', name: 'Web' },
    { id: 'b', name: 'Worker' },
  ];
  const cols: typeof columns = [
    ...columns,
    { id: 'platform', header: 'Platform', cell: ({ row }) => 'Host ' + row.original.id },
    { id: 'actions', cell: ({ row }) => <button>{'Open ' + row.original.name}</button> },
  ];
  const table = (data: TestRow[]) => <DataTable columns={cols} data={data} isLoading={false} />;
  const { rerender } = render(table(items));
  const row = within(screen.getByText('Web').closest('tr')!);
  expect(row.getByRole('button', { name: 'Open Web' })).toBeVisible();
  expect(screen.queryByText('Host a')).toBeNull();
  fireEvent.click(row.getByRole('checkbox'));
  fireEvent.click(row.getByRole('button', { name: 'Show row details' }));
  expect(screen.getByText('Host a')).toBeVisible();
  expect(screen.queryByText('Host b')).toBeNull();
  rerender(table([...items].reverse()));
  expect(screen.getByText('Host a')).toBeVisible();
  expect(screen.getByText('Web').closest('tr')?.nextElementSibling).toHaveTextContent('Host a');
  rerender(<DataTable columns={cols.filter((col) => col.id !== 'platform')} data={items} isLoading={false} />);
  expect(screen.getByRole('table')).toHaveClass('table-fixed');
  expect(screen.queryByRole('button', { name: /row details/ })).toBeNull();
  expect(screen.getByRole('button', { name: 'Open Web' })).toBeVisible();
  expect(screen.queryByText('Host a')).toBeNull();
  rerender(table(items));
  fireEvent.click(screen.getByRole('button', { name: 'Hide row details' }));
  expect(screen.queryByText('Host a')).toBeNull();
  mobile.mockReturnValue(false);
  rerender(table(items));
  expect(screen.getByText('Host b')).toBeVisible();
  expect(screen.getByRole('checkbox', { name: 'Select Web' })).toBeChecked();
  expect(screen.queryByRole('button', { name: 'Show row details' })).toBeNull();
});
