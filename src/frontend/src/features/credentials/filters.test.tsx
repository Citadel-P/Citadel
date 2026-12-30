import { screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { RegularResourceView } from '@/pages/regular-resource';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { CredentialComponents } from './index';

function renderCredentials(
  route: string,
  items: { name: string; usage: string; method: string; destination: string }[],
) {
  const credentials = items.map((item) => ({
    ...item,
    id: item.name,
    updatedAt: '2026-01-01T00:00:00Z',
    tags: [],
    configured: true,
    visibleUses: 0,
    capabilities: { canRead: true },
  }));
  server.use(
    http.get('*/api/v1/credentials', () => HttpResponse.json({ credentials, capabilities: { canWrite: true } })),
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
  );
  return renderCitadel(
    <RegularResourceView type="Credential" Components={CredentialComponents} showTaskSheet={false} />,
    {
      route,
      groups: { realtimeTransport: 'Disabled' },
    },
  );
}

it('keeps URL filters, counts and empty results in sync with the credential table', async () => {
  const { user } = renderCredentials('/credentials?usage=Registry&method=Token', [
    { name: 'release-bot', usage: 'Git', method: 'Token', destination: 'https://git.example.test' },
    { name: 'images', usage: 'Registry', method: 'DockerHub', destination: 'docker.io' },
  ]);
  expect(await screen.findByText('No credentials match your search or filters')).toBeVisible();
  expect(screen.getByText('0 of 2 credentials')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Remove Access token method filter' }));
  expect(await screen.findByRole('link', { name: 'images' })).toBeVisible();
  expect(screen.getByText('1 of 2 credentials')).toBeVisible();
  expect(screen.queryByRole('link', { name: 'release-bot' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Remove Container Registry resource type filter' }));
  expect(await screen.findByRole('link', { name: 'release-bot' })).toBeVisible();
  expect(screen.getByText('2 credentials')).toBeVisible();
  expect(screen.getByRole('columnheader', { name: /Resource type/ })).toBeVisible();
  expect(screen.getByText('Git Repository')).toBeVisible();
  expect(screen.getByText('Container Registry')).toBeVisible();
  await user.type(screen.getByRole('searchbox'), 'container registry');
  expect(await screen.findByText('1 of 2 credentials')).toBeVisible();
  expect(screen.getByRole('link', { name: 'images' })).toBeVisible();
});

it('includes SOPS in the Secret Provider filter and supports filtering by method', async () => {
  const { user } = renderCredentials('/credentials?usage=SecretProvider&method=SopsAge', [
    { name: 'stack-key', usage: 'Sops', method: 'SopsAge', destination: 'git:repo' },
    { name: 'vault', usage: 'SecretProvider', method: 'VaultKvV2', destination: 'https://vault.test' },
    { name: 'repo-login', usage: 'Git', method: 'Token', destination: 'https://git.test' },
  ]);
  expect(await screen.findByRole('link', { name: 'stack-key' })).toBeVisible();
  expect(screen.getByRole('cell', { name: 'Secret Provider' })).toBeVisible();
  expect(screen.getByRole('cell', { name: 'SOPS (age)' })).toBeVisible();
  expect(screen.queryByRole('link', { name: 'vault' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Remove SOPS (age) method filter' }));
  expect(await screen.findByRole('link', { name: 'vault' })).toBeVisible();
  expect(screen.getByRole('link', { name: 'stack-key' })).toBeVisible();
  expect(screen.queryByRole('link', { name: 'repo-login' })).toBeNull();
});
