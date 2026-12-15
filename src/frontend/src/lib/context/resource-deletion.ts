import { createContext } from 'react';

// Only the detail header can remove the displayed resource. Deleting a child
// from a tab (a token, binding, etc.) must leave the parent active.
export const ResourceDeletionScope = createContext<string | undefined>(undefined);
export const ResourceReadsPaused = createContext(false);
