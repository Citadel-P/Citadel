import { screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { PlatformConnectorType, PlatformStatus, PlatformType, type PlatformView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { PlatformHostDirectories } from './host-compose-directories';

const platform = {
  id: '019fffff-0000-7000-8000-000000000001',
  type: PlatformType.Docker,
  connectorType: PlatformConnectorType.Agent,
  status: PlatformStatus.Online,
} as PlatformView;
const url = `http://localhost/api/v1/platforms/${platform.id}/host-stack-roots`;

it.each([
  [PlatformConnectorType.Agent, 'Direct Agent'],
  [PlatformConnectorType.EdgeAgent, 'Edge Agent'],
] as const)('shows setup for %s and refreshes the configured directories', async (connectorType, executor) => {
  let configured = false;
  server.use(
    http.get(url, () =>
      HttpResponse.json(
        configured
          ? [
              { id: 'media-apps', canRender: true, canLink: true, writable: true, canEdit: false },
              { id: 'reports', canRender: false, canLink: true, writable: false, canEdit: false },
            ]
          : [],
      ),
    ),
  );
  const { user } = renderCitadel(<PlatformHostDirectories platform={{ ...platform, connectorType }} />);
  expect(await screen.findByText('Setup required')).toBeVisible();
  await user.click(screen.getByText('View setup instructions'));
  expect(screen.getByRole('button', { name: 'Containerized ' + executor })).toHaveAttribute('aria-pressed', 'true');
  await user.click(screen.getByRole('button', { name: 'Native ' + executor }));
  expect(screen.getByText(/export CITADEL_STACK_HOST_ROOTS/)).toBeVisible();
  configured = true;
  await user.click(screen.getByRole('button', { name: 'Check again' }));
  expect(await screen.findByText('media-apps')).toBeVisible();
  expect(screen.getByText('reports')).toBeVisible();
  expect(screen.getByText('Read/write')).toBeVisible();
  expect(screen.getByText('Read-only')).toBeVisible();
  expect(screen.getByText('Files only')).toBeVisible();
  expect(screen.queryByText('Setup required')).toBeNull();
});

it('shows directory IDs and setup help over HTTP without promising file access', async () => {
  server.use(
    http.get(url, () =>
      HttpResponse.json([
        { id: 'media-apps', requiresSecureConnection: true, canRender: false, writable: false, canLink: false },
      ]),
    ),
  );
  renderCitadel(<PlatformHostDirectories platform={platform} />);
  expect(await screen.findByText('media-apps')).toBeVisible();
  expect(screen.getByText('Connect locally or use HTTPS to link files')).toBeVisible();
  expect(screen.getByText('View setup instructions')).toBeVisible();
  expect(screen.queryByText('Insufficient permissions')).toBeNull();
  expect(screen.queryByText(/You can link and monitor files/)).toBeNull();
});

it('selects only the configuration for manual copying when HTTP has no clipboard API', async () => {
  server.use(http.get(url, () => HttpResponse.json([])));
  const { user } = renderCitadel(<PlatformHostDirectories platform={platform} />);
  await user.click(await screen.findByText('View setup instructions'));
  const original = Object.getOwnPropertyDescriptor(navigator, 'clipboard')!;
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: undefined });
  try {
    await user.click(screen.getByRole('button', { name: 'Copy directory configuration' }));
    expect(screen.getByText(/Automatic copying is unavailable/)).toBeVisible();
    expect(window.getSelection()?.toString()).toBe(screen.getByText(/^CITADEL_STACK_HOST_ROOTS=/).textContent);
    await user.click(screen.getByRole('button', { name: 'Native Direct Agent' }));
    expect(screen.queryByText(/Automatic copying is unavailable/)).toBeNull();
  } finally {
    Object.defineProperty(navigator, 'clipboard', original);
  }
});

it('offers manual copying after a denied clipboard write and clears the hint on retry', async () => {
  server.use(http.get(url, () => HttpResponse.json([])));
  const { user } = renderCitadel(<PlatformHostDirectories platform={platform} />);
  await user.click(await screen.findByText('View setup instructions'));
  await user.click(screen.getByRole('button', { name: 'Native Direct Agent' }));
  const button = screen.getByRole('button', { name: 'Copy directory configuration' });
  const example = screen.getByText(/^export CITADEL_STACK_HOST_ROOTS=/).textContent;
  const write = vi.spyOn(navigator.clipboard, 'writeText').mockRejectedValueOnce(new DOMException('Denied'));
  await user.click(button);
  expect(await screen.findByText(/Automatic copying is unavailable/)).toBeVisible();
  expect(window.getSelection()?.toString()).toBe(example);
  await user.click(button);
  expect(write).toHaveBeenLastCalledWith(example);
  expect(screen.queryByText(/Automatic copying is unavailable/)).toBeNull();
});

it('removes previously loaded directory IDs on access loss', async () => {
  let allowed = true;
  server.use(
    http.get(url, () =>
      allowed
        ? HttpResponse.json([{ id: 'team-projects', canRender: true, writable: true, canLink: false }])
        : HttpResponse.json({ detail: 'private diagnostic' }, { status: 403 }),
    ),
  );
  const { user } = renderCitadel(<PlatformHostDirectories platform={platform} />);
  expect(await screen.findByText('team-projects')).toBeVisible();
  expect(screen.getByText(/You can discover directories/)).toBeVisible();
  allowed = false;
  await user.click(screen.getByRole('button', { name: 'Check again' }));
  expect(await screen.findByText(/Ask an administrator/)).toBeVisible();
  expect(screen.queryByText('team-projects')).toBeNull();
  expect(screen.queryByText('private diagnostic')).toBeNull();
  expect(screen.queryByText('View setup instructions')).toBeNull();
});

it('does not request directory data from an offline Agent', () => {
  const request = vi.fn(() => HttpResponse.json([]));
  server.use(http.get(url, request));
  renderCitadel(<PlatformHostDirectories platform={{ ...platform, status: PlatformStatus.Offline }} />);
  expect(screen.getByText('Agent offline')).toBeVisible();
  expect(request).not.toHaveBeenCalled();
});
