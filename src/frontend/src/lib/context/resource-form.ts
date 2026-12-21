import { createContext } from 'react';

export const ResourceFormActionContext = createContext<{ mode: 'add' | 'edit'; label: string } | null>(null);
