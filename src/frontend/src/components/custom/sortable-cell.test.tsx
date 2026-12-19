import { screen, within } from '@testing-library/react';
import { DataTable } from '@/components/ui/data-table';
import * as viewport from '@/hooks/use-mobile';
import { renderCitadel } from '@/test/render-citadel';
import SortableCell from './sortable-cell';

it('keeps sorting in mobile column headers and renders expanded fields as plain labels', async () => {
  vi.spyOn(viewport, 'useIsMobile').mockReturnValue(true);
  const { user } = renderCitadel(
    <DataTable
      isLoading={false}
      mobileColumns={['name']}
      data={[{ id: 'a', name: 'Web', image: 'example/web' }]}
      columns={[
        { accessorKey: 'name', header: ({ column }) => <SortableCell cellName="Name" column={column} /> },
        { accessorKey: 'image', header: ({ column }) => <SortableCell cellName="Image" column={column} /> },
      ]}
    />,
  );
  const header = screen.getByRole('columnheader', { name: 'Name' });
  await user.click(within(header).getByRole('button'));
  expect(header).toHaveAttribute('aria-sort', 'ascending');
  await user.click(screen.getByRole('button', { name: 'Show row details' }));
  expect(screen.getByRole('term')).toHaveTextContent('Image');
  expect(screen.getByRole('definition')).toHaveTextContent('example/web');
  expect(within(screen.getByRole('term')).queryByRole('button')).toBeNull();
});

it('sorts from the column label without hover and announces both directions', async () => {
  const { user } = renderCitadel(
    <DataTable
      isLoading={false}
      data={[
        { id: 'b', name: 'Bravo' },
        { id: 'a', name: 'Alpha' },
      ]}
      columns={[{ accessorKey: 'name', header: ({ column }) => <SortableCell cellName="Name" column={column} /> }]}
    />,
  );
  const header = screen.getByRole('columnheader', { name: 'Name' });
  const button = within(header).getByRole('button', { name: 'Name' });
  await user.click(screen.getByText('Name'));
  expect(header).toHaveAttribute('aria-sort', 'ascending');
  expect(screen.getAllByRole('cell')[0]).toHaveTextContent('Alpha');
  button.focus();
  await user.keyboard('{Enter}');
  expect(header).toHaveAttribute('aria-sort', 'descending');
  expect(screen.getAllByRole('cell')[0]).toHaveTextContent('Bravo');
});
