import { screen, within } from '@testing-library/react';
import { StackGitChange, StackSource } from '@/api/generated/api.types';
import { createStack } from '@/test/factories/resources';
import { renderCitadel } from '@/test/render-citadel';
import { StacksTable } from './table';

const proxy = {
  serviceName: 'proxy',
  imageName: 'traefik:v3.8',
  lastCheckedAt: '2026-09-10T12:00:00Z',
  currentDigest: 'sha256:' + 'a'.repeat(64),
  remoteDigest: 'sha256:' + 'b'.repeat(64),
  updateAvailable: true,
  imageDetails: [
    {
      os: 'linux',
      architecture: 'amd64',
      currentVersion: 'v3.8.0',
      availableVersion: 'v3.8.3',
      rebuilt: false,
      release: {
        repository: 'traefik/traefik',
        tag: 'v3.8.3',
        url: 'https://github.com/traefik/traefik/releases/tag/v3.8.3',
      },
    },
  ],
};

it('opens the deployment comparison card directly on hover with the Stack service and compact digests', async () => {
  const stack = createStack({
    stackSource: StackSource.Host,
    stackUpdateState: { $type: 'WebEditor', recreateStackOnNewImageState: { autoUpdateStates: [proxy] } },
  });
  const { user } = renderCitadel(<StacksTable items={[stack]} isLoading={false} actions={{}} />);
  const trigger = screen.getByRole('button', { name: 'Update Available' });
  await user.hover(trigger);
  const card = within(await screen.findByRole('dialog', { name: 'Update Available' }));
  expect(card.getByRole('heading', { name: /traefik:v3.8.*proxy/ })).toBeVisible();
  expect(card.getByText('linux/amd64')).toBeVisible();
  expect(card.getByText('Running').parentElement).toHaveTextContent('v3.8.0');
  expect(card.getByText('Available').parentElement).toHaveTextContent('v3.8.3');
  expect(card.getByRole('link', { name: 'traefik/traefik · v3.8.3' })).toHaveAttribute(
    'href',
    proxy.imageDetails[0].release.url,
  );
  expect(card.queryByRole('button', { name: 'Image details' })).toBeNull();
  expect(card.getByText('aaaaaaaaaaaa')).toBeVisible();
  expect(card.queryByText(proxy.currentDigest)).toBeNull();
  await user.click(card.getByRole('button', { name: 'Copy available image digest' }));
  expect(await navigator.clipboard.readText()).toBe(proxy.remoteDigest);
  await user.click(card.getByRole('button', { name: 'Full digests' }));
  expect(card.getByText(proxy.currentDigest)).toBeVisible();
  expect(card.getByText(proxy.remoteDigest)).toBeVisible();
  await user.keyboard('{Escape}');
  expect(trigger).toHaveFocus();
});

it('labels current and unchecked services alongside an available image update', async () => {
  const web = {
    serviceName: 'web',
    imageName: 'nginx:alpine',
    lastCheckedAt: proxy.lastCheckedAt,
    currentDigest: 'sha256:25a0ee122bb0',
    remoteDigest: 'sha256:25a0ee122bb0',
    updateAvailable: false,
  };
  const worker = { ...web, serviceName: 'worker', lastCheckedAt: '0001-01-01T00:00:00Z', remoteDigest: null };
  const stack = createStack({
    stackSource: StackSource.Host,
    stackUpdateState: { $type: 'WebEditor', recreateStackOnNewImageState: { autoUpdateStates: [web, proxy, worker] } },
  });
  const { user } = renderCitadel(<StacksTable items={[stack]} isLoading={false} actions={{}} />);
  await user.hover(screen.getByRole('button', { name: 'Update Available' }));
  const card = within(await screen.findByRole('dialog', { name: 'Update Available' }));
  const webRow = within(card.getByRole('group', { name: 'web' }));
  expect(webRow.getByText('Up to date')).toBeVisible();
  expect(webRow.getByText('25a0ee122bb0')).toBeVisible();
  expect(card.getByRole('group', { name: 'worker' })).toHaveTextContent('Not checked');
  expect(card.getAllByRole('button', { name: 'Full digests' })).toHaveLength(1);
});

it('keeps Git warnings and expands only the requested service when multiple images change', async () => {
  const stack = createStack({
    stackSource: StackSource.Git,
    stackUpdateState: {
      $type: 'Git',
      recreateStackOnNewCommitState: {
        currentCommitSha: 'abc',
        remoteCommitSha: 'def',
        lastCheckedAt: proxy.lastCheckedAt,
        change: StackGitChange.MissingConfiguration,
      },
      recreateStackOnNewImageState: { autoUpdateStates: [proxy, { ...proxy, serviceName: 'fallback' }] },
    },
  });
  const { user } = renderCitadel(<StacksTable items={[stack]} isLoading={false} actions={{}} />);
  await user.click(screen.getByRole('button', { name: 'Update Available' }));
  const card = within(await screen.findByRole('dialog', { name: 'Update Available' }));
  expect(card.getByText(/required Compose or environment file is missing/)).toBeVisible();
  const [first, second] = card.getAllByRole('button', { name: 'Full digests' });
  await user.click(second);
  expect(first).toHaveAttribute('aria-expanded', 'false');
  expect(second).toHaveAttribute('aria-expanded', 'true');
  expect(card.getByText(proxy.currentDigest)).toBeVisible();
});

it.each([2, 5])('prioritizes %i changed images within the compact four-service limit', async (changed) => {
  const autoUpdateStates = Array.from({ length: 6 }, (_, index) => ({
    serviceName: 'service-' + index,
    imageName: 'app:latest',
    lastCheckedAt: '2026-09-10T12:00:00Z',
    currentDigest: 'sha256:applied',
    remoteDigest: index >= 6 - changed ? 'sha256:available' : 'sha256:applied',
    updateAvailable: index >= 6 - changed,
  }));
  const stack = createStack({
    stackUpdateState: { $type: 'WebEditor', recreateStackOnNewImageState: { autoUpdateStates } },
  });
  const { user } = renderCitadel(<StacksTable items={[stack]} isLoading={false} actions={{}} />);
  await user.click(screen.getByRole('button', { name: 'Update Available' }));
  const details = within(await screen.findByRole('dialog', { name: 'Update Available' }));
  const rows = details.getAllByText(/^service-/).map((el) => el.textContent);
  if (changed > 4) {
    expect(rows).toEqual(['service-1', 'service-2', 'service-3', 'service-4']);
    expect(details.getByRole('link', { name: 'View all image updates' })).toHaveAttribute(
      'href',
      `/stacks/edit/${stack.id}/`,
    );
  } else {
    expect(rows).toEqual(['service-4', 'service-5', 'service-0', 'service-1']);
    expect(details.getByText('+2 more services')).toBeInTheDocument();
    expect(details.queryByRole('link', { name: 'View all image updates' })).not.toBeInTheDocument();
  }
  expect(autoUpdateStates[0].serviceName).toBe('service-0');
});
