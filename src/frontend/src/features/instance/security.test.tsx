import { act, screen, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { instanceSecurity as snapshot } from '@/test/factories/instance';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import type { PlatformView } from '@/api/generated/api.types';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { InstanceSecurity } from './security';

const direct = { id: 'direct', name: 'East', connectorType: 'Agent', status: 'Online' } as PlatformView;
const edge = { id: 'edge', name: 'West', connectorType: 'EdgeAgent', status: 'Online' } as PlatformView;
const local = { id: 'local', name: 'Local', connectorType: 'Local', status: 'Online' } as PlatformView;

function withInventory(platforms: PlatformView[], platformsLive = true) {
  return (
    <PlatformInventoryContext.Provider value={{ platforms, platformsLive, isLoading: false }}>
      <InstanceSecurity />
    </PlatformInventoryContext.Provider>
  );
}

const endpoint = 'http://localhost/api/v1/instance/security';

it('separates negotiated API evidence, running policy, backend TLS and key sources', async () => {
  server.use(http.get(endpoint, () => HttpResponse.json({ ...snapshot, requireDirectAgentHttps: true })));
  const { user, container } = renderCitadel(withInventory([direct, edge]));
  expect(await screen.findByText(/0 to review · 0 unknown/)).toBeVisible();
  expect(screen.queryByRole('button', { name: /Refresh/ })).not.toBeInTheDocument();
  expect(container.querySelector('time')).toBeNull();
  expect(screen.queryByText('TLS_AES_256_GCM_SHA384')).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Technical details' }));
  expect(await screen.findByText('X25519MLKEM768')).toBeVisible();
  expect(screen.getByText('Hybrid key exchange')).toBeVisible();
  expect(within(screen.getByText('Database session').parentElement!).getByText('Reported')).toBeVisible();
  expect(screen.getByText('TLS_AES_256_GCM_SHA384')).toBeVisible();
  expect(screen.getByText('verify-full')).toBeVisible();
  expect(screen.getByText('TLSv1.3')).toBeVisible();
  expect(screen.getByText('Presented')).toBeVisible();
  expect(screen.getByText('HTTPS required')).toBeVisible();
  expect(screen.getByText('Environment')).toBeVisible();
  expect(screen.getByText('Data directory')).toBeVisible();
});

it('keeps an unseen proxy hop and an unavailable database sample unknown, then clears denied data', async () => {
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({ ...snapshot, ingress: { kind: 'ReverseProxy' }, databaseBackend: null }),
    ),
  );
  const fake = new FakeRealtimeConnection();
  const { user } = renderCitadel(withInventory([direct, edge]), {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  expect(await screen.findByText(/1 to review · 2 unknown/)).toBeVisible();
  expect(screen.getByRole('link', { name: 'API connection guide' })).toHaveAttribute(
    'href',
    'https://docs.citadelplane.com/operations/tls-and-secure-agent-transport/#recommended-reverse-proxy',
  );
  await user.click(screen.getByRole('button', { name: /API connection/ }));
  expect(screen.getByText(/Keep the cleartext connection/)).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Technical details' }));
  expect(await screen.findByText('Cleartext')).toBeVisible();
  for (const label of ['Client to proxy', 'Database session']) {
    expect(within(screen.getByText(label).parentElement!).getByText('Unknown')).toBeVisible();
  }
  expect(screen.queryByText('No TLS')).not.toBeInTheDocument();
  server.use(http.get(endpoint, () => new HttpResponse(null, { status: 403 })));
  act(() => {
    fake.reconnecting();
    fake.reconnected();
  });
  expect(await screen.findByText('Could not load control plane security.')).toBeVisible();
  expect(screen.queryByText('verify-full')).not.toBeInTheDocument();
});

it('links each check directly to its guide and explains how to change the running policy safely', async () => {
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({
        ...snapshot,
        databaseSslMode: 'verify-ca',
        ingress: { kind: 'Cleartext' },
        configuration: { ...snapshot.configuration, apiHttps: false, edgeHttps: false },
      }),
    ),
  );
  const { user } = renderCitadel(withInventory([direct, edge]));
  expect(await screen.findByText(/4 to review · 0 unknown/)).toBeVisible();
  const tls = 'operations/tls-and-secure-agent-transport/';
  for (const [title, page] of Object.entries({
    PostgreSQL: 'reference/environment-variables/#database-and-persistent-paths',
    'API connection': tls + '#plan-an-https-change',
    'Direct Agents': tls + '#secure-a-regular-agent',
    'Edge Agent endpoint': tls + '#secure-an-edge-agent',
    'Encryption and signing keys': 'operations/control-plane-recovery/#required-inputs',
  })) {
    const link = screen.getByRole('link', { name: title + ' guide' });
    expect(link).toHaveAttribute('href', 'https://docs.citadelplane.com/' + page);
    expect(link).toHaveAttribute('target', '_blank');
  }
  await user.click(screen.getByRole('button', { name: /PostgreSQL/ }));
  expect(screen.getByText(/does not verify the server name/)).toBeVisible();
  expect(screen.getByText(/sslmode=verify-full/)).toBeVisible();
  await user.click(screen.getByRole('button', { name: /Direct Agents/ }));
  expect(screen.getByText(/Move all Direct Agents/)).toBeVisible();
  expect(screen.getByRole('link', { name: 'Go to Runtime settings' })).toHaveAttribute('href', '#runtime');
});

it('keeps a classical handshake and file-backed keys informational when the database hop needs review', async () => {
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({
        ...snapshot,
        ingress: { kind: 'Tls', version: 'TLS 1.3', keyExchange: 'X25519' },
        requireDirectAgentHttps: true,
        databaseBackend: { encrypted: false, clientCertificate: false },
        configuration: { ...snapshot.configuration, externalEncryptionKey: false },
      }),
    ),
  );
  renderCitadel(withInventory([]));
  expect(await screen.findByText(/1 to review · 0 unknown/)).toBeVisible();
  expect(screen.getByRole('button', { name: /PostgreSQL/ })).toHaveTextContent('without TLS');
  expect(screen.getByRole('button', { name: /API connection/ })).toHaveTextContent('TLS 1.3 · X25519');
  expect(screen.getByRole('button', { name: /Encryption and signing keys/ })).toHaveTextContent('Information');
});

it('keeps policy visible without Platform entries, including Build Pool-only deployments', async () => {
  server.use(http.get(endpoint, () => HttpResponse.json(snapshot)));
  const { user, rerender } = renderCitadel(withInventory([]));
  expect(await screen.findByText(/1 to review · 0 unknown/)).toBeVisible();
  expect(screen.getByText(/including Build Pool Agents/)).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Technical details' }));
  expect(screen.getByText('HTTP permitted')).toBeVisible();
  expect(screen.getByText('Edge public URL')).toBeVisible();
  rerender(withInventory([local]));
  expect(screen.getByText(/1 to review · 0 unknown/)).toBeVisible();
  expect(screen.queryByRole('link', { name: /View platform security/ })).not.toBeInTheDocument();
});

it('keeps review counts and reports unknown coverage until inventory reconnects', async () => {
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({
        ...snapshot,
        configuration: { ...snapshot.configuration, edgeHttps: false },
      }),
    ),
  );
  const { rerender } = renderCitadel(withInventory([direct, edge]));
  expect(await screen.findByText(/2 to review · 0 unknown/)).toBeVisible();
  rerender(withInventory([direct, edge], false));
  expect(screen.getByText(/2 to review · 1 unknown · Platform inventory unavailable/)).toBeVisible();
  rerender(withInventory([]));
  expect(screen.getByText(/2 to review · 0 unknown/)).toBeVisible();
});

it('links each expanded Agent check to only its online Platforms and removes stale links', async () => {
  server.use(http.get(endpoint, () => HttpResponse.json(snapshot)));
  const other = { ...direct, id: 'other', name: 'North' };
  const offline = { ...direct, id: 'offline', name: 'South', status: 'Offline' } as PlatformView;
  const { user, rerender } = renderCitadel(withInventory([direct, edge, other, offline, local]));
  await user.click(await screen.findByRole('button', { name: /Direct Agents/ }));
  const platformLinks = () => screen.queryAllByRole('link', { name: /View platform security for/ });
  expect(platformLinks()).toHaveLength(2);
  for (const { id, name } of [direct, other]) {
    const link = screen.getByRole('link', { name: 'View platform security for ' + name });
    expect(link).toHaveAttribute('href', '/platforms/edit/' + id + '#security');
    expect(link).toHaveAttribute('target', '_blank');
  }
  await user.click(screen.getByRole('button', { name: /Edge Agent endpoint/ }));
  expect(screen.getByRole('link', { name: 'View platform security for West' })).toHaveAttribute(
    'href',
    '/platforms/edit/edge#security',
  );
  rerender(withInventory([edge]));
  expect(platformLinks()).toHaveLength(1);
  rerender(withInventory([edge], false));
  expect(platformLinks()).toHaveLength(0);
});
