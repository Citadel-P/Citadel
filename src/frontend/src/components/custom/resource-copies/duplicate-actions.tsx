import { useNavigate } from 'react-router';
import { ResourceCopyKind, type ResourceCopyEligibility } from '@/api/generated/api.types';
import { DuplicateMenu } from '@/components/custom/duplicate-menu';
import { hasCapabilities } from '@/lib/resource-capabilities';

export type CopySource = {
  id: string;
  platformId?: string | null;
  copyEligibility?: ResourceCopyEligibility | null;
};

export const copyDataDisabledReason = (eligibility?: ResourceCopyEligibility | null) =>
  eligibility?.status === 'Available'
    ? undefined
    : (eligibility?.reason ?? 'Copy availability could not be checked. Refresh the resource to try again.');

const paths = { Deployment: 'deployments', Stack: 'stacks', SwarmService: 'swarm-services' };

export function duplicateConfigurationPath(kind: ResourceCopyKind, source: CopySource) {
  const target = kind === ResourceCopyKind.SwarmService ? `platforms/${source.platformId}/services` : paths[kind];
  return `/${target}/add?duplicateFrom=${source.id}`;
}

export function DuplicateWorkloadAction({
  resources,
  kind,
  submenu = false,
}: {
  resources: CopySource | CopySource[];
  kind: ResourceCopyKind;
  submenu?: boolean;
}) {
  const navigate = useNavigate();
  const selected = Array.isArray(resources) ? resources : [resources];
  const source = selected[0];
  const disabled = selected.length !== 1 || !hasCapabilities(source, ['canRead', 'canWrite']);
  return (
    <DuplicateMenu
      submenu={submenu}
      side="top"
      disabled={disabled}
      dataDisabledReason={copyDataDisabledReason(source?.copyEligibility)}
      onSelect={(mode) => {
        if (disabled || !source) return;
        if (mode === 'data') navigate(`/${paths[kind]}/edit/${source.id}/?duplicate=data`);
        else navigate(duplicateConfigurationPath(kind, source));
      }}
    />
  );
}
