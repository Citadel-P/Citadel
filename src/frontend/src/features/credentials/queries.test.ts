import { QueryClient } from '@tanstack/react-query';
import { credentialKeys, invalidateCredentials } from './queries';

it('invalidates every credential list and only the affected usage and config', async () => {
  const client = new QueryClient();
  const changed = [
    credentialKeys.list(),
    ['listCredentials', { query: { usage: 'Git' } }],
    credentialKeys.config('a'),
    credentialKeys.usage('a'),
  ];
  const retained = [credentialKeys.config('b'), credentialKeys.usage('b'), ['listRegistries', {}]];
  for (const key of [...changed, ...retained]) client.setQueryData(key, { data: {} });
  await invalidateCredentials(client, ['a']);
  for (const key of changed) expect(client.getQueryState(key)?.isInvalidated).toBe(true);
  for (const key of retained) expect(client.getQueryState(key)?.isInvalidated).toBe(false);
  client.clear();
});
