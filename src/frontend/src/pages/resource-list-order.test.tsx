import { renderHook } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { NetworkComponents } from '@/features/docker-resources/networks';
import { VolumeComponents } from '@/features/docker-resources/volumes';

const items = [
  { id: '3', name: 'uploads' },
  { id: '1', name: 'cache' },
  { id: '2', name: 'pgdata' },
];
vi.mock('@/features/docker-resources/volumes/hooks/useVolumesGroup', () => ({
  useVolumesGroup: () => ({ volumes: { volumes: items }, isLoading: false }),
}));
vi.mock('@/features/docker-resources/networks/hooks/useNetworksGroup', () => ({
  useNetworksGroup: () => ({ networks: { networks: items }, isLoading: false }),
}));

it.each([
  ['Volumes', VolumeComponents.useData!],
  ['Networks', NetworkComponents.useData!],
])('lists %s by name whatever order Docker returns', (_, useData) => {
  const { result } = renderHook(() => useData('platform'), { wrapper: MemoryRouter });
  expect((result.current.items as typeof items).map((item) => item.name)).toEqual(['cache', 'pgdata', 'uploads']);
});
