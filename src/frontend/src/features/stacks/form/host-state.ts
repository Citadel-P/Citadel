import { atom } from 'jotai';

// Only tell sibling Stack actions which editor has unsaved changes.
export const dirtyHostStack = atom<string | undefined>(undefined);
