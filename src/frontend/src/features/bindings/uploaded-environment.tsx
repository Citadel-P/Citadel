import { useState } from 'react';
import {
  ResourceBindingScope,
  type DeploymentView,
  type ManagedSwarmServiceView,
  type WorkloadSops,
} from '@/api/generated/api.types';
import {
  SopsBindingEditor,
  SopsBindingsTab,
  SopsCredentialControl,
  SopsCredentialRequired,
  SopsSetupInstructions,
  type SopsDialog,
} from './sops';
import { useSopsTest } from './useSopsTest';
import { useMutate, useRead } from '@/lib/hooks';
import { hasCapability } from '@/lib/resource-capabilities';
import { prepareSwarmServiceSpecForWrite } from '@/lib/use-workload-draft';

type Workload = DeploymentView | ManagedSwarmServiceView;

export function useUploadedEnvironmentActor(writable: boolean, creating?: 'Deployment' | 'SwarmService') {
  const { data } = useRead('getCurrentProfile', undefined, { enabled: writable });
  const actor = data?.data;
  if (!writable || actor?.authentication?.isSharedAccount !== false) return;
  if (creating && !actor.authorization?.isAdministrator) {
    const allowed =
      creating === 'SwarmService'
        ? actor.authorization?.canCreateSwarmServiceBindings
        : actor.authorization?.canCreateDeploymentBindings;
    if (!allowed) return;
  }
  return actor.id;
}

function canManageSops(resource: Workload) {
  return !!resource.capabilities?.canViewResourceBindings && hasCapability(resource, 'canWrite');
}

export function UploadedEnvironmentRequired({ resource }: { resource: Workload }) {
  const actor = useUploadedEnvironmentActor(canManageSops(resource));
  return <SopsCredentialRequired allowed={!!actor} />;
}

export function UploadedEnvironmentBindingsTab({ resource }: { resource: Workload }) {
  const actor = useUploadedEnvironmentActor(canManageSops(resource));
  const file = resource.spec?.sops;
  const service = 'dockerServiceId' in resource;
  const target = (service ? 'swarmService:' : 'deployment:') + resource.platformId;
  return (
    <SopsBindingsTab
      resource={resource}
      scope={service ? ResourceBindingScope.SwarmService : ResourceBindingScope.Deployment}
      actor={actor}
      paths={actor && file ? [file.path] : []}
      target={target}>
      {(dialog) =>
        file ? (
          <BindingEditor resource={resource} file={file} target={target} dialog={dialog} />
        ) : (
          <SopsSetupInstructions onClose={dialog.onClose}>
            In Config → Environment, use Load .env to upload a SOPS-encrypted dotenv file. Save the{' '}
            {service ? 'Service' : 'Deployment'}, then return to Bindings to connect an age credential.
          </SopsSetupInstructions>
        )
      }
    </SopsBindingsTab>
  );
}

function BindingEditor({
  resource,
  file,
  target,
  dialog,
}: {
  resource: Workload;
  file: WorkloadSops;
  target: string;
  dialog: SopsDialog;
}) {
  const { id, rowVersion } = resource;
  const service = 'dockerServiceId' in resource;
  const { mode, onClose, onSaved, onTestStart } = dialog;
  const removing = mode === 'remove';
  const [credential, setCredential] = useState(file.credentialId ?? undefined);
  const review = useMutate(service ? 'reviewSwarmServiceSops' : 'reviewDeploymentSops', {
    meta: { suppressErrorToast: true },
  });
  const update = useMutate(service ? 'updateSwarmService' : 'updateDeployment', {
    onSuccess: (_, { data }) => onSaved(data.spec?.sops?.credentialId),
  });
  const verification = useSopsTest({
    enabled: !removing,
    credential,
    onTestStart,
    inspect: (signal, credentialId) =>
      review.savePrivate({
        ...(service ? { id } : { deploymentId: id }),
        data: { rowVersion, credentialId },
        params: { signal },
      }),
  });
  const { material } = verification;
  const verified = verification.verified?.materialRevision === material ? verification.verified : undefined;
  const error =
    verification.verified && !verified ? 'The credential changed. Reload and test access again.' : verification.error;
  const changed = credential !== file.credentialId || (material != null && material !== file.materialRevision);
  const save = () => {
    const sops = {
      path: file.path,
      revision: file.revision,
      credentialId: removing ? null : credential,
      materialRevision: removing ? null : verified?.materialRevision,
    };
    update.mutate(
      service
        ? {
            id,
            data: {
              rowVersion,
              // Omission preserves the saved revisions without reprocessing unrelated file bindings.
              spec: prepareSwarmServiceSpecForWrite({ ...resource.spec, configFiles: undefined, sops }),
            },
          }
        : { deploymentId: id, data: { rowVersion, spec: { sops } } },
      { onSuccess: onClose },
    );
  };
  return (
    <SopsBindingEditor
      dialog={dialog}
      pending={update.isPending}
      changed={changed}
      save={removing || verified ? save : undefined}>
      <code className="text-xs break-all">{file.path}</code>
      <div className="flex flex-wrap items-center gap-2">
        <SopsCredentialControl
          target={target}
          summary={mode === 'test'}
          locked={update.isPending}
          verification={{ ...verification, verified: verified && { keys: verified.names.length } }}
          include={setCredential}
        />
        {error && (
          <span role="alert" className="w-full text-xs text-destructive">
            {error}
          </span>
        )}
      </div>
    </SopsBindingEditor>
  );
}
