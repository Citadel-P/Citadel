import { createContext, type ReactElement } from 'react';

// The primary action is already visible beside the overflow trigger.
export const CompactHeader = createContext<{ primaryAction?: ReactElement } | null>(null);
