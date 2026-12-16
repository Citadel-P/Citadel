import { screen, within } from '@testing-library/react';
import { DataTable } from '@/components/ui/data-table';
import { renderCitadel } from '@/test/render-citadel';
import SortableCell from './sortable-cell';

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
