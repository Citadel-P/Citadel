import { PluralResourceMap, SwarmResourcePathMap, type DockerResourceType, type SwarmResourceType } from '@/api/types';

const dockerInventory: DockerResourceType[] = ['Container', 'Image', 'Volume', 'Network'];
const swarmInventory: SwarmResourceType[] = Object.values(SwarmResourcePathMap);

export const platformInventory = {
  docker: dockerInventory,
  swarm: swarmInventory,
};

export type PlatformInventoryGroup = keyof typeof platformInventory;
type InventoryResource = DockerResourceType | SwarmResourceType;

export const inventorySegment = (resource: InventoryResource) => PluralResourceMap[resource].toLowerCase();

export function platformInventoryGroup(segment: string): PlatformInventoryGroup | undefined {
  if (dockerInventory.some((resource) => inventorySegment(resource) === segment.toLowerCase())) return 'docker';
  if (Object.hasOwn(SwarmResourcePathMap, segment)) return 'swarm';
  return undefined;
}

export const platformInventoryPath = (platformId: string, segment: string) => `/platforms/${platformId}/${segment}`;
