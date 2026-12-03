import { useLocalStorage } from '@/hooks/useLocalStorage';
import { Info } from 'lucide-react';
import { NetworkView } from '@/api/generated/api.types';
import { DetailFacts, DetailSection } from '@/components/custom/resource-detail';

export const NetworkOverview = ({ network }: { network: NetworkView }) => {
  const [open, setOpen] = useLocalStorage('network-overview-open', true);
  const allocations = network.ipam?.config ?? [];
  const [allocation] = allocations;
  return (
    <DetailSection
      title="Network overview"
      description="Driver, scope, and address allocation."
      icon={Info}
      collapse={{ open, onOpenChange: setOpen }}>
      <DetailFacts
        resource={network}
        items={[
          { label: 'Driver', value: network.driver },
          { label: 'Scope', value: network.scope },
          ...(allocations.length > 1
            ? [{ label: 'IP allocations', value: `${allocations.length} configured` }]
            : allocation
              ? [
                  { label: 'Subnet', value: allocation.subnet },
                  { label: 'Gateway', value: allocation.gateway },
                ]
              : []),
          { label: 'Attachable', value: network.attachable ? 'Yes' : 'No' },
          { label: 'Internal network', value: network.internal ? 'Yes' : 'No' },
          { label: 'Ingress', value: network.ingress ? 'Yes' : 'No' },
        ]}
      />
    </DetailSection>
  );
};
