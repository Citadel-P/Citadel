import { createContext } from 'react';
import type { Row } from './model';

export const PanelContext = createContext<{
  rows: Row[];
  open: boolean;
  dispatch: React.Dispatch<
    { type: 'toggle' | 'clear' } | { type: 'remove' | 'select' | 'restore' | 'hide' | 'pin'; key: string }
  >;
} | null>(null);
