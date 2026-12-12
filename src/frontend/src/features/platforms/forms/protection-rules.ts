import { PlatformProtection } from '@/api/generated/api.types';

export const rules: Record<PlatformProtection, string> = {
  Privileged: 'Block privileged execution',
  EngineControlMount: 'Block engine-control mounts',
  HostNamespaces: 'Isolate host namespaces',
  HostDevices: 'Block host devices',
  HostStorage: 'Restrict host storage',
  AdditionalCapabilities: 'Block added Linux capabilities',
  ConfinementOverride: 'Keep runtime confinement',
  NoNewPrivileges: 'Require no-new-privileges',
  NonRoot: 'Require a non-root user',
  ReadOnlyRoot: 'Require a read-only root filesystem',
  UnsafeSysctls: 'Restrict unsafe sysctls',
};

export const ruleDescriptions: Partial<Record<PlatformProtection, string>> = {
  EngineControlMount: 'Protects access to the Docker engine socket.',
  HostStorage: 'Covers bind mounts and inherited mounts.',
  HostNamespaces: 'Also covers namespaces of other containers.',
  UnsafeSysctls: 'Allows only supported namespaced kernel settings.',
  ConfinementOverride: 'Covers seccomp, AppArmor and SELinux overrides.',
  NoNewPrivileges: 'Stops processes gaining privileges through setuid binaries.',
  NonRoot: 'The user must be a numeric UID other than 0.',
};

export const lockedProtection = PlatformProtection.EngineControlMount;

export const protectionGroups = [
  {
    title: 'Host access',
    rules: [
      PlatformProtection.EngineControlMount,
      PlatformProtection.HostStorage,
      PlatformProtection.HostDevices,
      PlatformProtection.HostNamespaces,
      PlatformProtection.UnsafeSysctls,
    ],
  },
  {
    title: 'Container privileges',
    rules: [
      PlatformProtection.Privileged,
      PlatformProtection.AdditionalCapabilities,
      PlatformProtection.ConfinementOverride,
      PlatformProtection.NoNewPrivileges,
      PlatformProtection.NonRoot,
      PlatformProtection.ReadOnlyRoot,
    ],
  },
] as const satisfies readonly { title: string; rules: readonly PlatformProtection[] }[];
