import { Copy, Download, History, RotateCcw, Server } from 'lucide-react';
import type { CategorizedResource } from '@/components/custom/category-colors';
import { CitadelIcons } from '@/lib/icons';

export const labels = {
  pull: 'Pull image',
  deploy: 'Apply Deployment',
  stack: 'Deploy Stack',
  stackRollback: 'Roll back Stack',
  backupRun: 'Backup',
  backupRestoreRun: 'Restore',
  workflow: 'Run workflow',
  scriptRun: 'Run Script',
  build: 'Build',
  copy: 'Copy',
  swarmService: 'Update service',
  swarmNodeAgents: 'Update node Agents',
};
export type Kind = keyof typeof labels;

export const visuals = {
  pull: [Download, 'images'],
  deploy: [CitadelIcons.Deployment, 'deployments'],
  stack: [CitadelIcons.Stack, 'stacks'],
  stackRollback: [History, 'stacks'],
  backupRun: [CitadelIcons.BackupPolicy, 'backups'],
  backupRestoreRun: [RotateCcw, 'backups'],
  workflow: [CitadelIcons.Workflow, 'workflows'],
  scriptRun: [CitadelIcons.Script, 'scripts'],
  build: [CitadelIcons.Build, 'builds'],
  copy: [Copy, 'volumes'],
  swarmService: [CitadelIcons.SwarmService, 'services'],
  swarmNodeAgents: [Server, 'platforms'],
} satisfies Record<Kind, [React.ElementType, CategorizedResource]>;
