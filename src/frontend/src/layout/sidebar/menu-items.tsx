import { KeyRound, Settings, MonitorCog } from 'lucide-react';
import { JSX } from 'react';
import { CitadelIcons, HistoryIcon } from '@/lib/icons';
interface IMenuItem {
  group: string;
  separator?: boolean;
  items: ISubMenuItem[];
}

interface ISubMenuItem {
  icon?: JSX.Element;
  label: string;
  route?: string | null;
  expanded?: boolean;
  active?: boolean;
  disabled?: boolean;
  disabledReason?: string;
  access?: 'administrator' | 'alertRules' | 'bindings' | 'tags';
  children?: ISubMenuItem[];
}

const renderIcon = (Icon?: React.ComponentType<{ className?: string }>, className = 'w-3.5 h-3.5') => {
  if (!Icon) return <></>;
  return <Icon className={className} />;
};

const MenuItems: IMenuItem[] = [
  {
    group: '',
    items: [{ icon: renderIcon(CitadelIcons.Dashboard), label: 'Dashboard', route: '/' }],
  },
  {
    group: 'Infrastructure',
    items: [
      { icon: renderIcon(CitadelIcons.Platform), label: 'Platforms', route: '/platforms' },
      { icon: renderIcon(CitadelIcons.BackupPolicy), label: 'Backups', route: '/backup-policies' },
    ],
  },
  {
    group: 'Orchestration',
    items: [
      { icon: renderIcon(CitadelIcons.Deployment), label: 'Deployments', route: '/deployments' },
      { icon: renderIcon(CitadelIcons.Stack), label: 'Stacks', route: '/stacks' },
      { icon: renderIcon(CitadelIcons.SwarmService), label: 'Swarm Services', route: '/swarm-services' },
    ],
  },
  {
    group: 'Automation',
    items: [
      { icon: renderIcon(CitadelIcons.Workflow), label: 'Workflows', route: '/workflows' },
      { icon: renderIcon(CitadelIcons.Script), label: 'Scripts', route: '/scripts' },
    ],
  },
  {
    group: 'Builds',
    items: [
      { icon: renderIcon(CitadelIcons.Build), label: 'Build Projects', route: '/builds' },
      { icon: renderIcon(CitadelIcons.BuildAgentPool), label: 'Build Pools', route: '/build-pools' },
    ],
  },
  {
    group: 'Providers',
    items: [
      { icon: renderIcon(CitadelIcons.GitRepository), label: 'Git Repositories', route: '/git-repos' },
      { icon: renderIcon(CitadelIcons.Registry), label: 'Container Registries', route: '/registries' },
    ],
  },
  {
    group: 'Monitoring',
    items: [
      { icon: renderIcon(CitadelIcons.Alert), label: 'Alerts', route: '/alerts' },
      { icon: renderIcon(HistoryIcon), label: 'History', route: '/activities' },
    ],
  },
];

export const UtilityItems: ISubMenuItem[] = [
  {
    icon: <Settings className="w-4 h-4" />,
    label: 'Configuration',
    children: [
      { icon: renderIcon(CitadelIcons.Dashboard), label: 'Dashboards', route: '/dashboards' },
      {
        icon: renderIcon(CitadelIcons.AlertRule),
        label: 'Alert Rules',
        route: '/alert-rules',
        access: 'alertRules',
      },
      {
        icon: renderIcon(CitadelIcons.Binding),
        label: 'Bindings',
        route: '/bindings',
        access: 'bindings',
      },
      { icon: renderIcon(CitadelIcons.Credential), label: 'Credentials', route: '/credentials' },
      {
        icon: renderIcon(CitadelIcons.Tag),
        label: 'Tags',
        route: '/tags',
        access: 'tags',
      },
    ],
  },
  {
    icon: renderIcon(MonitorCog),
    label: 'Administration',
    access: 'administrator',
    children: [
      { icon: renderIcon(CitadelIcons.Instance), label: 'Instance', route: '/instance', access: 'administrator' },
      { icon: renderIcon(CitadelIcons.Access), label: 'Access', route: '/access', access: 'administrator' },
      {
        icon: renderIcon(CitadelIcons.OidcProvider),
        label: 'OIDC Providers',
        route: '/oidc-providers',
        access: 'administrator',
      },
      {
        icon: renderIcon(CitadelIcons.Updates),
        label: 'Updates',
        route: '/updates',
        access: 'administrator',
      },
      {
        icon: <KeyRound className="w-3.5 h-3.5" />,
        label: 'License',
        route: '/license',
        access: 'administrator',
      },
    ],
  },
];

export { MenuItems, type IMenuItem, type ISubMenuItem };
