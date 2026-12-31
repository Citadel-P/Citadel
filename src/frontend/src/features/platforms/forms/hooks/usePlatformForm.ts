import {
  CreatePlatformInput,
  EdgeEnrollmentView,
  PlatformConnectorType,
  PlatformPatch,
  PlatformAvailability,
  PlatformType,
  PlatformView,
} from '@/api/generated/api.types';
import { useMutate, useRead } from '@/lib/hooks';
import { useQueryClient } from '@tanstack/react-query';
import { useCallback, useState } from 'react';
import { useNavigate } from 'react-router';
import { toast } from 'sonner';

export type PlatformFormInput = Omit<CreatePlatformInput, 'availability'> &
  Partial<PlatformAvailability> & {
    resumePreset?: string;
    agentDockerCommand?: string;
    agentHubPublicKey?: string;
    edgeEnrollmentAction?: string;
    edgeDockerCommand?: string;
  };

export const createDefaultPlatformInput = (
  connectorType: PlatformConnectorType = PlatformConnectorType.Local,
): PlatformFormInput => ({
  name: '',
  enabled: true,
  windows: [],
  address: connectorType === PlatformConnectorType.Agent ? '' : null,
  description: null,
  type: PlatformType.Docker,
  connectorType,
  pruneHistoricalSwarmTaskContainers: true,
  tagIds: [],
});

export const platformToFormInput = (platform: PlatformView): PlatformFormInput => ({
  ...platform.availability,
  agentId: platform.connectorType === PlatformConnectorType.Agent ? platform.id : null,
  name: platform.name,
  address: platform.address,
  description: platform.description ?? null,
  type: platform.type,
  connectorType: platform.connectorType,
  pruneHistoricalSwarmTaskContainers: platform.pruneHistoricalSwarmTaskContainers ?? true,
  tagIds: platform.tags?.map((tag) => tag.id) ?? [],
});

export function useCanManageAvailability(mode: 'add' | 'edit', platform?: PlatformView) {
  const { data: profile } = useRead('getCurrentProfile', undefined, { enabled: false });
  return (mode === 'add' || !!platform?.availability) && profile?.data?.authorization?.isAdministrator === true;
}

export const usePlatformForm = (mode: 'add' | 'edit' = 'add', platform?: PlatformView) => {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const createPlatform = useMutate('createPlatform');
  const updatePlatform = useMutate('updatePlatform');
  const createEnrollment = useMutate('createEdgeAgentEnrollment');
  const [createdPlatform, setCreatedPlatform] = useState<PlatformView>();
  const [enrollment, setEnrollment] = useState<EdgeEnrollmentView>();
  const platformId = platform?.id;
  const enrollmentPlatformId = createdPlatform?.id ?? platformId;

  const generateEnrollment = useCallback(
    async (platformId: string) => {
      const response = await createEnrollment.mutateAsync({ id: platformId });
      setEnrollment(response.data);
      return response.data;
    },
    [createEnrollment],
  );

  const save = useCallback(
    async (input: PlatformFormInput) => {
      const connectorType = input.connectorType ?? PlatformConnectorType.Local;
      const isAgent = connectorType === PlatformConnectorType.Agent;
      const isEdge = connectorType === PlatformConnectorType.EdgeAgent;
      const address = isAgent
        ? (input.address ?? '').trim()
        : mode === 'edit'
          ? (input.address ?? platform?.address ?? '').trim()
          : null;
      const current = platform?.availability;
      const { enabled, reason = null, resumeAt = null, windows = [] } = input;
      const availabilityChanged =
        enabled !== undefined &&
        (enabled !== (current?.enabled ?? true) ||
          reason !== (current?.reason ?? null) ||
          resumeAt !== (current?.resumeAt ?? null) ||
          JSON.stringify(windows) !== JSON.stringify(current?.windows ?? []));
      const platformInput = {
        ...(availabilityChanged && { availability: { enabled, reason, resumeAt, windows } }),
        name: input.name.trim(),
        address,
        description: input.description ?? null,
        type: input.type ?? PlatformType.Docker,
        connectorType,
        pruneHistoricalSwarmTaskContainers: input.pruneHistoricalSwarmTaskContainers ?? true,
      } satisfies PlatformPatch;

      if (mode === 'edit') {
        if (!platformId) return;

        const response = await updatePlatform.mutateAsync({ id: platformId, data: platformInput });

        await Promise.all([
          queryClient.invalidateQueries({ queryKey: ['getPlatfom', { id: platformId }] }),
          queryClient.invalidateQueries({ queryKey: ['listPlatforms'] }),
        ]);

        toast.success(`Platform "${response.data.name}" updated`);
        return;
      }

      const payload: CreatePlatformInput = {
        ...platformInput,
        agentId: isAgent ? input.agentId : null,
        tagIds: input.tagIds ?? [],
      };

      const response = await createPlatform.mutateAsync({ data: payload });
      const created = response.data;
      // Keep the saved connector stable while list refresh and form reset run
      // before navigation (or Edge Agent enrollment).
      setCreatedPlatform(created);
      await queryClient.invalidateQueries({ queryKey: ['listPlatforms'] });

      if (!isEdge) {
        toast.success(`Platform "${created.name}" created`);
        navigate('/platforms');
        return;
      }

      toast.success(`Edge Agent platform "${created.name}" created`);

      try {
        await generateEnrollment(created.id);
      } catch (error) {
        const detail = (error as any)?.error?.detail ?? (error as Error)?.message;
        toast.error('Platform created, but enrollment token generation failed', { description: detail });
      }
    },
    [
      createPlatform,
      generateEnrollment,
      mode,
      navigate,
      platform?.address,
      platform?.availability,
      platformId,
      queryClient,
      updatePlatform,
    ],
  );

  const regenerateEnrollment = useCallback(async () => {
    if (!enrollmentPlatformId || createEnrollment.isPending) return;

    try {
      await generateEnrollment(enrollmentPlatformId);
      toast.success('Enrollment token generated');
    } catch (error) {
      const detail = (error as any)?.error?.detail ?? (error as Error)?.message;
      toast.error('Failed to generate enrollment token', { description: detail });
    }
  }, [createEnrollment.isPending, enrollmentPlatformId, generateEnrollment]);

  return {
    createdPlatform,
    enrollment,
    isPending: createPlatform.isPending || updatePlatform.isPending || createEnrollment.isPending,
    validationErrors:
      createPlatform.validationErrors || updatePlatform.validationErrors || createEnrollment.validationErrors,
    save,
    regenerateEnrollment,
  };
};

// getRandomValues also works when a self-hosted Core is accessed over private HTTP.
export function createAgentId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = Array.from(bytes, (value) => value.toString(16).padStart(2, '0')).join('');
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}
