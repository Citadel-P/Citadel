import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { act, screen, waitFor, within } from '@testing-library/react';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { http, HttpResponse } from 'msw';
import { DirectAgentPolicy } from './direct-agent-policy';

const status = {
  revision: 3,
  policy: 'Bound',
  managedByFile: false,
  active: true,
  negotiatedGroup: 'X25519MLKEM768',
  proofs: 2,
  failures: 0,
};
const agentId = '7fb4c244-485a-4b80-9611-b29e456adf65';

it('displays verified session evidence and keeps file-managed policies read-only', () => {
  renderCitadel(<DirectAgentPolicy agentId={agentId} status={{ ...status, managedByFile: true }} />);
  expect(screen.getByText(/Verified TLS 1.3 · X25519MLKEM768/)).toBeVisible();
  expect(screen.getByText(/Ed25519 \+ ML-DSA-44/)).toBeVisible();
  expect(screen.getByText(/Managed by the Core enrollment file/)).toBeVisible();
  expect(screen.queryByText('Manage Direct identity')).toBeNull();
});

it('withholds verified session details during an interruption and the following refresh', async () => {
  const fake = new FakeRealtimeConnection();
  const policy = (refreshing: boolean) => (
    <DirectAgentPolicy agentId={agentId} status={status} refreshing={refreshing} />
  );
  const { rerender } = renderCitadel(policy(false), {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  expect(await screen.findByText(/Verified TLS/)).toBeVisible();
  act(() => fake.reconnecting());
  expect(screen.queryByText(/Verified TLS/)).not.toBeInTheDocument();
  rerender(policy(true));
  act(() => fake.reconnected());
  expect(screen.queryByText(/Verified TLS/)).not.toBeInTheDocument();
  rerender(policy(false));
  expect(screen.getByText(/Verified TLS/)).toBeVisible();
});

it.each([true, false])('confirms revocation against the displayed revision for buildPool=%s', async (buildPool) => {
  const changes: unknown[] = [];
  server.use(
    http.post('http://localhost/api/v1/platforms/agent/setup/policy', async ({ request }) => {
      changes.push(await request.json());
      return HttpResponse.json({ agentId, direct: { ...status, policy: 'Revoked', revision: 4 } });
    }),
  );
  const { user } = renderCitadel(<DirectAgentPolicy agentId={agentId} status={status} buildPool={buildPool} />);
  await user.click(screen.getByText('Manage Direct identity'));
  expect(screen.getByRole('button', { name: 'Replace identity' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Revoke access' }));
  const dialog = within(await screen.findByRole('dialog'));
  expect(changes).toHaveLength(0);
  await user.type(dialog.getByLabelText('Enter revoke to confirm'), 'revoke');
  await user.click(dialog.getByRole('button', { name: 'Revoke access' }));
  await waitFor(() => expect(changes).toEqual([{ agentId, buildPool, revision: 3, policy: 'Revoked' }]));
});

it('rejects short pasted values before sending and accepts the full dual public key', async () => {
  const { user } = renderCitadel(<DirectAgentPolicy agentId={agentId} status={{ ...status, policy: 'Signed' }} />);
  await user.click(screen.getByText('Manage Direct identity'));
  const input = screen.getByLabelText('Agent public key');
  await user.click(input);
  await user.paste('AAAA');
  const enroll = screen.getByRole('button', { name: 'Enroll identity' });
  expect(enroll).toBeDisabled();
  await user.clear(input);
  await user.paste('A'.repeat(1792));
  expect(enroll).toBeEnabled();
});
