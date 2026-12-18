import { screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { RegularResourceView } from '@/pages/regular-resource';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { CredentialComponents } from './index';

it('keeps URL filters, counts and empty results in sync with the credential table', async () => {
  const credentials = [
    { name: 'release-bot', usage: 'Git', method: 'Token', destination: 'https://git.example.test' },
    { name: 'images', usage: 'Registry', method: 'DockerHub', destination: 'docker.io' },
  ].map((item) => ({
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
  const { user } = renderCitadel(
    <RegularResourceView type="Credential" Components={CredentialComponents} showTaskSheet={false} />,
    { route: '/credentials?usage=Registry&method=Token', groups: { realtimeTransport: 'Disabled' } },
  );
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
