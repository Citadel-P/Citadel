import { act, waitFor } from '@testing-library/react';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { useResourceSnapshot } from './useResourceSnapshot';

it.each(['clear', 'ignore'] as const)(
  'scopes detail snapshots by ID and respects the %s deletion policy',
  async (onDelete) => {
    const fake = new FakeRealtimeConnection();
    const key = ['getBackupPolicy', { id: 'a' }];
    function Detail() {
      useResourceSnapshot('a', {
        operation: 'getBackupPolicy',
        groupName: 'backup-policy:a',
        eventName: 'BackupPolicyInfoUpdated',
        onDelete,
      });
      return null;
    }
    const { queryClient, unmount } = renderCitadel(<Detail />, {
      groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
    });
    await waitFor(() => expect(fake.listenerCount('BackupPolicyInfoUpdated')).toBe(1));
    const cancel = vi.spyOn(queryClient, 'cancelQueries');
    act(() => fake.emit('BackupPolicyInfoUpdated', { id: 'b' }, 'update'));
    expect(cancel).not.toHaveBeenCalled();
    const policy = { id: 'a', name: 'Daily' };
    act(() => fake.emit('BackupPolicyInfoUpdated', policy, 'update'));
    expect(cancel).toHaveBeenCalledWith({ queryKey: key, exact: true });
    expect(queryClient.getQueryData(key)).toEqual({ data: policy });
    act(() => fake.emit('BackupPolicyInfoUpdated', policy, 'delete'));
    expect(queryClient.getQueryData(key)).toEqual(onDelete === 'clear' ? null : { data: policy });
    unmount();
    expect(fake.listenerCount('BackupPolicyInfoUpdated')).toBe(0);
  },
);
