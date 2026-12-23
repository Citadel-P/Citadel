import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { instanceSecurity as snapshot } from '@/test/factories/instance';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import type { PlatformView } from '@/api/generated/api.types';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { InstanceSecurity } from './security';

const direct = {
  id: 'direct',
  name: 'East',
  connectorType: 'Agent',
  address: 'https://east.example.test',
  status: 'Online',
} as PlatformView;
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

const poolsEndpoint = 'http://localhost/api/v1/buildAgentPools';

beforeEach(() => {
  server.use(http.get(poolsEndpoint, () => HttpResponse.json({ pools: [], capabilities: {} })));
});

it('separates negotiated API evidence, running policy, backend TLS and key sources', async () => {
  server.use(http.get(endpoint, () => HttpResponse.json({ ...snapshot, requireDirectAgentHttps: true })));
  const { user, container } = renderCitadel(withInventory([direct, edge]));
  expect(await screen.findByRole('button', { name: /Direct Agents/ })).toHaveTextContent('HTTPS required');
  expect(screen.queryByText(/needs? attention/)).not.toBeInTheDocument();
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
  expect(screen.getAllByText('HTTPS required')).toHaveLength(2);
  expect(screen.getByText('Hybrid (PQC)').parentElement).toHaveTextContent('Configured');
  expect(screen.getByText('Direct Agent policy').nextElementSibling).toHaveTextContent('Configured');
  expect(screen.getByRole('button', { name: /Cryptographic keys/ })).toHaveTextContent('Mixed sources');
  expect(screen.getByText('AES-256-GCM').closest('dt')!.nextElementSibling).toHaveTextContent('Environment');
  expect(screen.getByText('HS256').closest('dt')!.nextElementSibling).toHaveTextContent('Data directory');
  expect(screen.getByText('Ed25519 + ML-DSA-44').closest('dt')!.nextElementSibling).toHaveTextContent('Data directory');
});

it('distinguishes proxy-reported HTTPS from the observed socket without inferring the public TLS group', async () => {
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({
        ...snapshot,
        ingress: { kind: 'ReverseProxy', httpsReported: true },
        databaseSslMode: 'disable',
        databaseBackend: { encrypted: false, clientCertificate: false },
      }),
    ),
  );
  const { user } = renderCitadel(withInventory([edge]));
  expect(await screen.findByText('1 setting needs attention')).toBeVisible();
  expect(screen.queryByText(/check unavailable/)).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: /API connection/ })).toHaveTextContent('HTTPS via proxy');
  expect(screen.getByRole('button', { name: /PostgreSQL/ })).toHaveTextContent(
    'Check that the database network is private',
  );
  await user.click(screen.getByRole('button', { name: 'Technical details' }));
  expect(screen.getByText('Browser → proxy').nextElementSibling).toHaveTextContent(/HTTPS\s*Reported/);
  expect(screen.getByText('Proxy → Core').nextElementSibling).toHaveTextContent(/Cleartext\s*Observed/);
  expect(screen.getByText('TLS key exchange').nextElementSibling).toHaveTextContent('Unknown');
  expect(screen.queryByText(/Hybrid key exchange|Verified/)).not.toBeInTheDocument();
});

it.each([false, true])(
  'reports a custom signer independently of the JWT and encryption environment settings (%s)',
  async (external) => {
    server.use(
      http.get(endpoint, () =>
        HttpResponse.json({
          ...snapshot,
          configuration: {
            ...snapshot.configuration,
            customAgentSigningKey: true,
            externalEncryptionKey: external,
            externalSigningKey: external,
          },
        }),
      ),
    );
    const { user } = renderCitadel(withInventory([]));
    const keys = await screen.findByRole('button', { name: /Cryptographic keys/ });
    expect(keys).toHaveTextContent(external ? 'Externally supplied' : 'Mixed sources');
    await user.click(keys);
    expect(screen.getByText(/custom signing file separately/)).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Technical details' }));
    expect(screen.getByText('Direct Agent signing').nextElementSibling).toHaveTextContent('Custom file');
    expect(screen.getByText('JWT signing').nextElementSibling).toHaveTextContent(
      external ? 'Environment' : 'Data directory',
    );
  },
);

it('keeps an unseen proxy hop and an unavailable database sample unknown, then clears denied data', async () => {
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({
        ...snapshot,
        ingress: { kind: 'ReverseProxy', httpsReported: false },
        databaseBackend: null,
      }),
    ),
  );
  const fake = new FakeRealtimeConnection();
  const { user } = renderCitadel(withInventory([direct, edge]), {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  expect(await screen.findByText(/1 setting needs attention · 2 checks unavailable/)).toBeVisible();
  expect(screen.getByRole('link', { name: 'API connection guide' })).toHaveAttribute(
    'href',
    'https://docs.citadelplane.com/operations/tls-and-secure-agent-transport/#recommended-reverse-proxy',
  );
  await user.click(screen.getByRole('button', { name: /API connection/ }));
  expect(screen.getByText(/Keep the cleartext connection/)).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Technical details' }));
  expect(await screen.findByText('Cleartext')).toBeVisible();
  for (const label of ['Browser → proxy', 'Database session']) {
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
  expect(await screen.findByText(/4 settings need attention/)).toBeVisible();
  const tls = 'operations/tls-and-secure-agent-transport/';
  for (const [title, page] of Object.entries({
    PostgreSQL: 'reference/environment-variables/#database-and-persistent-paths',
    'API connection': tls + '#plan-an-https-change',
    'Direct Agents': tls + '#secure-a-regular-agent',
    'Edge Agent endpoint': tls + '#secure-an-edge-agent',
    'Cryptographic keys': 'operations/control-plane-recovery/#required-inputs',
  })) {
    const link = screen.getByRole('link', { name: title + ' guide' });
    expect(link).toHaveAttribute('href', 'https://docs.citadelplane.com/' + page);
    expect(link).toHaveAttribute('target', '_blank');
  }
  expect(screen.getByRole('button', { name: /PostgreSQL/ })).toHaveTextContent('Hostname unverified');
  expect(screen.getByRole('button', { name: /Direct Agents/ })).toHaveTextContent('HTTPS optional');
  expect(screen.getByRole('button', { name: /Direct Agents/ })).toHaveTextContent('1 HTTPS URL');
  expect(screen.queryByText(/east\.example\.test/)).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: /Edge Agent endpoint/ })).toHaveTextContent('HTTP');
  expect(screen.queryByText('Review')).not.toBeInTheDocument();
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
  expect(await screen.findByText(/1 setting needs attention/)).toBeVisible();
  expect(screen.getByRole('button', { name: /PostgreSQL/ })).toHaveTextContent('without TLS');
  expect(screen.getByRole('button', { name: /API connection/ })).toHaveTextContent('TLS 1.3 · X25519');
  expect(screen.getByRole('button', { name: /Cryptographic keys/ })).toHaveTextContent('Citadel-managed');
});

it('keeps unused policies in details and out of the overview and its count', async () => {
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({
        ...snapshot,
        databaseSslMode: 'disable',
        configuration: { ...snapshot.configuration, edgeHttps: false },
      }),
    ),
  );
  const { user, rerender } = renderCitadel(withInventory([]));
  expect(await screen.findByText('1 setting needs attention')).toBeVisible();
  expect(screen.getByRole('button', { name: /PostgreSQL/ })).toHaveTextContent('TLS disabled');
  expect(screen.queryByRole('button', { name: /Direct Agents|Edge Agent endpoint/ })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Technical details' }));
  expect(screen.getByText('HTTPS optional')).toBeVisible();
  expect(screen.getByText('Edge public URL')).toBeVisible();
  rerender(withInventory([local, { ...direct, status: 'Offline' } as PlatformView]));
  expect(screen.getByText('1 setting needs attention')).toBeVisible();
  expect(screen.queryByRole('button', { name: /Direct Agents|Edge Agent endpoint/ })).not.toBeInTheDocument();
});

it('drops stale Agent rows and recomputes attention counts after reconnect', async () => {
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({
        ...snapshot,
        configuration: { ...snapshot.configuration, edgeHttps: false },
      }),
    ),
  );
  const { rerender } = renderCitadel(withInventory([direct, edge]));
  expect(await screen.findByText('2 settings need attention')).toBeVisible();
  rerender(withInventory([direct, edge], false));
  expect(screen.getByText('Platform inventory unavailable')).toBeVisible();
  expect(screen.queryByRole('button', { name: /Direct Agents|Edge Agent endpoint/ })).not.toBeInTheDocument();
  rerender(withInventory([edge]));
  expect(screen.getByText('1 setting needs attention')).toBeVisible();
  rerender(withInventory([]));
  expect(screen.queryByText(/needs? attention|inventory unavailable/)).not.toBeInTheDocument();
});

it('counts live Edge Build Pools without mistaking validation for a live Direct Agent', async () => {
  const pool = { id: 'p1', name: 'Builder', enabled: true, connectionStatus: 'Connected' };
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({ ...snapshot, configuration: { ...snapshot.configuration, edgeHttps: false } }),
    ),
    http.get(poolsEndpoint, () =>
      HttpResponse.json({
        pools: [pool, { id: 'p2', enabled: true, lastValidationStatus: 'Ready' }],
        capabilities: {},
      }),
    ),
  );
  const fake = new FakeRealtimeConnection();
  const { user } = renderCitadel(withInventory([local]), {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  const button = await screen.findByRole('button', { name: /Edge Agent endpoint/ });
  expect(button).toHaveTextContent('1 connected Build Pool');
  expect(screen.queryByRole('button', { name: /Direct Agents/ })).not.toBeInTheDocument();
  await user.click(button);
  expect(screen.getByText(/Connected Build Pools · Builder/)).toBeVisible();
  act(() => fake.reconnecting());
  expect(screen.queryByRole('button', { name: /Edge Agent endpoint/ })).not.toBeInTheDocument();
  act(() => fake.reconnected());
  expect(await screen.findByRole('button', { name: /Edge Agent endpoint/ })).toBeVisible();
  act(() => fake.emit('BuildAgentPoolInfoUpdated', { ...pool, connectionStatus: 'Offline' }, 'update'));
  await waitFor(() => expect(screen.queryByRole('button', { name: /Edge Agent endpoint/ })).not.toBeInTheDocument());
  expect(screen.queryByText(/needs attention/)).not.toBeInTheDocument();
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
