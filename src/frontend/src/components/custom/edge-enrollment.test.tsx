import { act, fireEvent, render, screen } from '@testing-library/react';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { EdgeEnrollment } from './edge-enrollment';

it.each(['platform', 'build pool'] as const)(
  'reports the last connected %s protocol without inferring TLS',
  (target) => {
    const field = (connectionStatus: string, protocolVersion?: number) => (
      <EdgeEnrollment target={target} edgeStatus={{ connectionStatus, protocolVersion }} />
    );
    const { rerender } = render(field('Connected', 3));
    expect(screen.getByText(/Protocol v3/)).toHaveTextContent('Ed25519 + ML-DSA-44');
    expect(screen.queryByText(/TLS|Reconnect/)).not.toBeInTheDocument();
    rerender(field('Offline', 3));
    expect(screen.queryByText(/Hybrid/)).not.toBeInTheDocument();
    rerender(field('Connected'));
    expect(screen.queryByText(/Hybrid/)).not.toBeInTheDocument();
  },
);

it('stops reporting a connected Agent when the browser loses realtime updates', async () => {
  const fake = new FakeRealtimeConnection();
  renderCitadel(
    <EdgeEnrollment target="platform" edgeStatus={{ connectionStatus: 'Connected', protocolVersion: 3 }} />,
    {
      groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
    },
  );
  expect(await screen.findByText('Connected')).toBeVisible();
  act(() => fake.reconnecting());
  expect(screen.getByText('Status unavailable')).toBeVisible();
  expect(screen.queryByText(/Protocol v3/)).not.toBeInTheDocument();
});

it.each(['platform', 'build pool'] as const)('limits %s replacement tokens to pending identities', (target) => {
  const onRegenerate = vi.fn();
  const field = (connectionStatus: string, agentFingerprint?: string) => (
    <EdgeEnrollment target={target} edgeStatus={{ connectionStatus, agentFingerprint }} onRegenerate={onRegenerate} />
  );
  const { rerender } = render(field('PendingEnrollment'));
  expect(screen.getByRole('button', { name: 'Generate Enrollment Token' })).toBeEnabled();
  rerender(field('PendingEnrollment', 'bound'));
  expect(screen.getByText(/original data volume/)).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Replace Enrollment Token' }));
  expect(onRegenerate).toHaveBeenCalledOnce();
  for (const status of ['Connected', 'Offline', 'Revoked']) {
    rerender(field(status, 'bound'));
    expect(screen.queryByRole('button')).not.toBeInTheDocument();
  }
  expect(screen.getByText(new RegExp('new ' + target))).toBeVisible();
});
