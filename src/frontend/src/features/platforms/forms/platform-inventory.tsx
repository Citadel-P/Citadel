import { Navigate, useNavigate, useParams } from 'react-router';
import { PluralResourceMap } from '@/api/types';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { CitadelIcons } from '@/lib/icons';
import ResourcePage from '@/pages/resource';
import {
  inventorySegment,
  platformInventory,
  platformInventoryGroup,
  platformInventoryPath,
  type PlatformInventoryGroup,
} from '../platform-inventory';

export function PlatformInventory({ platformId, group }: { platformId: string; group: PlatformInventoryGroup }) {
  const { type = '' } = useParams();
  const segment = type.toLowerCase();
  const navigate = useNavigate();
  const options = platformInventory[group];
  if (platformInventoryGroup(type) !== group) {
    return <Navigate to={platformInventoryPath(platformId, inventorySegment(options[0]))} replace />;
  }

  const selector = (
    <Select value={segment} onValueChange={(segment) => navigate(platformInventoryPath(platformId, segment))}>
      <SelectTrigger
        aria-label={group === 'docker' ? 'Docker resource' : 'Swarm resource'}
        className="min-w-36 shadow-none">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {options.map((resource) => {
          const Icon = CitadelIcons[resource];
          const segment = inventorySegment(resource);
          return (
            <SelectItem key={resource} value={segment}>
              <Icon aria-hidden="true" />
              {PluralResourceMap[resource]}
            </SelectItem>
          );
        })}
      </SelectContent>
    </Select>
  );
  return <ResourcePage toolbarControl={selector} showTaskSheet={group === 'docker' && segment !== 'images'} />;
}
