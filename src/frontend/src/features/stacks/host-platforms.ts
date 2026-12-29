import { PlatformType, type PlatformView } from '@/api/generated/api.types';

export function canSelectHostPlatform(platform: PlatformView, admin: boolean) {
  const descriptor = platform.platformDescriptor;
  return (
    platform.type === PlatformType.Docker &&
    (descriptor?.$type !== 'Docker' || !descriptor.osType || descriptor.osType.toLowerCase() === 'linux') &&
    (admin || !!platform.capabilities?.canManageHostStackFiles)
  );
}
