import { createContext, useContext, useRef, type ReactNode, type RefObject } from 'react';

// The action bar can sit outside the table (or act on grouped rows). Let the
// table clear its own row IDs and report the change through onSelectionChange.
const TableSelection = createContext<RefObject<(() => void) | null> | null>(null);

export function TableSelectionScope({ children }: { children: ReactNode }) {
  const reset = useRef<(() => void) | null>(null);
  return <TableSelection.Provider value={reset}>{children}</TableSelection.Provider>;
}

export const useTableSelectionReset = () => useContext(TableSelection);
