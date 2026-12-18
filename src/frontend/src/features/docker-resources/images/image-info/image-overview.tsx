import { useLocalStorage } from '@/hooks/useLocalStorage';
import { Info } from 'lucide-react';
import { ImageUpdateStatus } from '../update-status';
import { ImageInspectionView } from '@/api/generated/api.types';
import { DetailFacts, DetailSection } from '@/components/custom/resource-detail';
import { RegistryDisplay } from '@/components/custom/registry-display';
import { byteTransform } from '@/lib/bytes.helper';
import { Timestamp } from '@/components/custom/timestamp';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';

export const ImageOverview = ({ image }: { image: ImageInspectionView }) => {
  const formatDateTime = useProfileDateTimeFormatter();
  const [open, setOpen] = useLocalStorage('image-overview-open', true);
  return (
    <DetailSection
      title="Image overview"
      description="Build platform, origin, and image size."
      icon={Info}
      collapse={{ open, onOpenChange: setOpen }}>
      <DetailFacts
        resource={image}
        items={[
          { label: 'Operating system', value: image.os },
          { label: 'Architecture', value: image.architecture },
          { label: 'Update status', value: <ImageUpdateStatus updates={image.updates} compact /> },
          { label: 'Size', value: byteTransform(image.size, 2) },
          {
            label: 'Container Registry',
            value: image.registry ? <RegistryDisplay registry={image.registry} /> : 'Not linked',
          },
          { label: 'Created', value: <Timestamp value={image.created} formatDateTime={formatDateTime} /> },
          { label: 'Exposed ports', value: image.exposedPorts?.join(', ') || 'None' },
        ]}
      />
    </DetailSection>
  );
};
