import { VolumeBackupCoverage } from '../volume-backup-coverage';
import { useLocalStorage } from '@/hooks/useLocalStorage';
import { Info } from 'lucide-react';
import { VolumeView } from '@/api/generated/api.types';
import { DetailFacts, DetailSection } from '@/components/custom/resource-detail';
import { byteTransform } from '@/lib/bytes.helper';
import { Timestamp } from '@/components/custom/timestamp';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';

export const VolumeOverview = ({ volume }: { volume: VolumeView }) => {
  const formatDateTime = useProfileDateTimeFormatter();
  const [open, setOpen] = useLocalStorage('volume-overview-open', true);
  const size = volume.usageData?.size;
  return (
    <DetailSection
      title="Volume overview"
      description="Storage location, driver, and size reported by Docker."
      icon={Info}
      collapse={{ open, onOpenChange: setOpen }}>
      <DetailFacts
        resource={volume}
        items={[
          { label: 'Driver', value: volume.driver },
          { label: 'Scope', value: volume.scope },
          {
            label: 'Size',
            value:
              size != null && Number.isFinite(Number(size)) && Number(size) >= 0
                ? byteTransform(size, 2)
                : 'Not available',
          },
          { label: 'Created', value: <Timestamp value={volume.createdAt} formatDateTime={formatDateTime} /> },
          { label: 'Mount point', value: volume.mountpoint || 'Not available' },
          ...(volume.backupCoverage
            ? [{ label: 'Backup coverage', value: <VolumeBackupCoverage volume={volume} /> }]
            : []),
        ]}
      />
    </DetailSection>
  );
};
