import { StockFeatures, Column } from '@tanstack/react-table';
import { ArrowDown, ArrowUp, ArrowUpDown } from 'lucide-react';
import { useContext } from 'react';
import { TableDetailLabelContext } from '@/components/ui/table';

interface SortButtonProps<T extends object> {
  cellName: string;
  column: Column<StockFeatures, T, unknown>;
}

const SortableCell = <T extends object>({ column, cellName }: SortButtonProps<T>) => {
  if (useContext(TableDetailLabelContext)) return cellName;
  const sort = column.getIsSorted();
  const Icon = sort === 'asc' ? ArrowUp : sort === 'desc' ? ArrowDown : ArrowUpDown;
  return (
    <button
      type="button"
      className="group flex min-h-8 w-full items-center justify-between gap-2 rounded-sm focus-visible:outline-ring"
      title={`Sort by ${cellName}`}
      onClick={() => column.toggleSorting(sort === 'asc')}>
      {cellName}
      <Icon
        aria-hidden="true"
        className={
          sort
            ? 'size-4 text-foreground'
            : 'size-4 opacity-60 max-md:hidden [@media(hover:hover)]:opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100'
        }
      />
    </button>
  );
};

export default SortableCell;
