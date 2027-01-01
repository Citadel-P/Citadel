import DopplerMark from '@/assets/doppler.svg';
import InfisicalMark from '@/assets/infisical.svg?react';
import VaultMark from '@/assets/vault.svg?react';
import { ResourceType } from '@/api/types';
import {
  Activity,
  RefreshCw,
  Workflow,
  Cable,
  ChevronsLeftRightEllipsis,
  Hammer,
  createLucideIcon,
  DatabaseBackup,
  Warehouse,
  GitBranch,
  KeyRound,
  Layers,
  Megaphone,
  Network,
  Rocket,
  Rss,
  Server,
  ServerCog,
  Shield,
  Tag as TagIcon,
  TriangleAlert,
  User,
  UserKey,
  Users,
  Webhook,
  FileBraces,
  ServerPlus,
  Boxes,
  FileCode2,
  ListTodo,
  Box,
  HardDrive,
  LayoutDashboard,
} from 'lucide-react';

export { ClipboardClock as HistoryIcon, ListVideo as OperationsIcon } from 'lucide-react';

// Marks from infisical.com/images/v2/infisical-logo.svg, doppler.com/brand
// and @hashicorp/flight-icons 5.3.0 (vault-24). Keep Doppler's gradient IDs isolated.
function DopplerMarkIcon({ className }: { className?: string }) {
  return <img src={DopplerMark} alt="" aria-hidden="true" className={className} />;
}

export const secretProviderIcons = {
  Infisical: InfisicalMark,
  Doppler: DopplerMarkIcon,
  VaultKvV2: VaultMark,
};

export function bindingSourceIcon(source: string) {
  if (source === 'Vault / OpenBao') return secretProviderIcons.VaultKvV2;
  if (source === 'Infisical' || source === 'Doppler') return secretProviderIcons[source];
}

export const DockerIcon = createLucideIcon('DockerIcon', [
  [
    'path',
    {
      key: 'hull',
      d: 'M3 15c1 4 4 6 9 6 9 0 12-6 11-10h-5v-3h-4v3h-3v-5H7v5H3v4z',
      strokeWidth: '2',
      strokeLinecap: 'round',
      strokeLinejoin: 'round',
    },
  ],
  ['rect', { key: 'container-left', x: '7', y: '7', width: '3', height: '3', rx: '0.5' }],
  ['rect', { key: 'container-center', x: '11', y: '7', width: '3', height: '3', rx: '0.5' }],
  ['rect', { key: 'container-right', x: '15', y: '7', width: '3', height: '3', rx: '0.5' }],
]);

export const CitadelIcons: Record<ResourceType, React.ComponentType<{ className?: string }>> = {
  Dashboard: LayoutDashboard,
  Workflow,
  ['Updates']: RefreshCw,
  ['Instance']: ServerCog,
  ['Deployment']: Rocket,
  ['SwarmService']: Boxes,
  ['Registry']: Cable,
  ['Platform']: Server,
  ['Stack']: Layers,
  ['Container']: Box,
  ['Image']: Layers,
  ['Network']: Network,
  ['Volume']: HardDrive,
  ['Node']: Network,
  ['Service']: Boxes,
  ['Task']: ListTodo,
  ['Secret']: KeyRound,
  ['Config']: FileCode2,
  ['Alert']: TriangleAlert,
  ['AlertRule']: Megaphone,
  ['AlertChannel']: Rss,
  ['License']: KeyRound,
  ['GitRepository']: GitBranch,
  ['Credential']: KeyRound,
  ['Webhook']: Webhook,
  ['Script']: FileBraces,
  ['Build']: Hammer,
  ['BuildAgentPool']: ServerPlus,
  ['BackupRepository']: Warehouse,
  ['BackupPolicy']: DatabaseBackup,
  ['Access']: UserKey,
  ['Team']: Users,
  ['User']: User,
  ['ServiceAccount']: UserKey,
  ['Role']: Shield,
  ['Binding']: ChevronsLeftRightEllipsis,
  ['Tag']: TagIcon,
  ['OidcProvider']: Shield,
  ['Activity']: Activity,
};

export const GitHubIcon = createLucideIcon('GitHubIcon', [
  [
    'path',
    {
      key: 'mark',
      d: 'M12 2C6.5 2 2 6.5 2 12a10 10 0 0 0 6.8 9.5c.5.1.7-.2.7-.5v-2c-2.8.6-3.4-1.4-3.4-1.4-.5-1.2-1.2-1.6-1.2-1.6-1-.7.1-.7.1-.7 1 .1 1.6 1 1.6 1 .9 1.6 2.6 1.1 3.2.8a2.5 2.5 0 0 1 .7-1.6c-2.2-.3-4.5-1.1-4.5-5A4 4 0 0 1 8 8.1a3.7 3.7 0 0 1 .1-2.8s.8-.3 2.7 1a9.2 9.2 0 0 1 5 0c1.8-1.3 2.7-1 2.7-1a3.7 3.7 0 0 1 .1 2.8A4 4 0 0 1 19 12c0 3.9-2.3 4.7-4.5 5a2.6 2.6 0 0 1 .8 2v3c0 .3.2.6.7.5A10 10 0 0 0 22 12c0-5.5-4.5-10-10-10z',
    },
  ],
]);

export const GitLabIcon = createLucideIcon('GitLabIcon', [['path', { d: 'M12 22l9-7-4-12h-1l-4 9-4-9H7L3 15l9 7z' }]]);
