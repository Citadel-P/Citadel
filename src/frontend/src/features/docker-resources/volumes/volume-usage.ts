import type { VolumeView } from '@/api/generated/api.types';

export function volumeUsage(volume: VolumeView): boolean | 'unknown' {
  if (volume.isStale) return 'unknown';
  const count = volume.usageData?.refCount;
  if (volume.inUse || volume.containers.length || (count != null && count > 0)) return true;
  return volume.inUse === false && count === 0 ? false : 'unknown';
}
