import { FileKey, Globe, UserRound } from 'lucide-react';
import { CredentialMethod as Method } from '@/api/generated/api.types';
import { CitadelIcons, DockerIcon, GitHubIcon, secretProviderIcons } from '@/lib/icons';

export const methods = {
  Sops: [Method.SopsAge],
  Git: [Method.Token, Method.Basic, Method.SshKey],
  SecretProvider: [Method.VaultKvV2, Method.Infisical, Method.Doppler],
  Registry: [Method.DockerHub, Method.GitHub, Method.Custom],
};
export type Usage = keyof typeof methods;

export const usageOptions = [
  {
    value: 'Git',
    label: 'Git Repository',
    icon: CitadelIcons.GitRepository,
    description: 'Clone and sync source code.',
  },
  {
    value: 'Registry',
    label: 'Container Registry',
    icon: CitadelIcons.Registry,
    description: 'Pull and push container images.',
  },
  {
    value: 'SecretProvider',
    label: 'Secret Provider',
    icon: CitadelIcons.Secret,
    description: 'Read external secrets or decrypt environment files.',
  },
] as const;

// Group SOPS for display only. Bindings use methods.SecretProvider for individual secret lookups.
export const usageOption = (usage?: string) =>
  usageOptions.find((option) => option.value === (usage === 'Sops' ? 'SecretProvider' : usage));

export const usageLabel = (usage: string) => usageOption(usage)?.label ?? usage;

export const methodLabels: Record<Method, string> = {
  Infisical: 'Infisical',
  Doppler: 'Doppler',
  VaultKvV2: 'Vault / OpenBao · KV v2',
  Token: 'Access token',
  Basic: 'Username and password',
  SopsAge: 'SOPS (age)',
  SshKey: 'SSH private key',
  DockerHub: 'Docker Hub',
  GitHub: 'GitHub Container Registry',
  Custom: 'Custom registry',
};

export const methodIcons = {
  ...secretProviderIcons,
  Token: CitadelIcons.Credential,
  Basic: UserRound,
  SshKey: FileKey,
  SopsAge: FileKey,
  DockerHub: DockerIcon,
  GitHub: GitHubIcon,
  Custom: Globe,
};

export function fixedHost(method: Method) {
  return method === Method.Doppler
    ? 'https://api.doppler.com'
    : method === Method.DockerHub
      ? 'docker.io'
      : method === Method.GitHub
        ? 'ghcr.io'
        : undefined;
}
