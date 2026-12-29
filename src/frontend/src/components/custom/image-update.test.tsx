import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { ImageUpdateTarget } from '@/api/generated/api.types';
import { ImageUpdate } from './image-update';

const release = { repository: 'owner/app', tag: 'v1.2.0', url: 'https://github.com/owner/app/releases/tag/v1.2.0' };
const target: ImageUpdateTarget = {
  os: 'linux',
  architecture: 'arm',
  variant: 'v7',
  currentVersion: '1.3.0',
  availableVersion: '1.2.0',
  rebuilt: false,
  release,
};

it('preserves version order and exposes the release, platform and copyable full digests', async () => {
  const user = userEvent.setup();
  const currentDigest = 'sha256:' + 'a'.repeat(64);
  const remoteDigest = 'sha256:' + 'b'.repeat(64);
  render(<ImageUpdate state={{ imageDetails: [target], currentDigest, remoteDigest }} image="owner/app:latest" />);
  expect(screen.getByText('1.3.0 → 1.2.0')).toBeVisible();
  const link = screen.getByRole('link', { name: 'View release' });
  expect(link).toHaveAttribute('href', release.url);
  expect(link).toHaveAttribute('rel', 'noopener noreferrer');
  const details = screen.getByRole('button', { name: 'Image details' });
  expect(details).toHaveAttribute('aria-expanded', 'false');
  await user.click(details);
  expect(details).toHaveAttribute('aria-expanded', 'true');
  expect(screen.getByText('owner/app:latest')).toBeVisible();
  expect(screen.getByText('linux/arm/v7')).toBeVisible();
  const source = screen.getByRole('link', { name: 'owner/app · v1.2.0' });
  expect(source).toBeVisible();
  expect(source).toHaveAttribute('href', release.url);
  expect(source).toHaveAttribute('target', '_blank');
  expect(source).toHaveAttribute('rel', 'noopener noreferrer');
  expect(screen.getByRole('link', { name: 'View release' })).toBe(link);
  for (const [label, digest] of [
    ['running', currentDigest],
    ['available', remoteDigest],
  ]) {
    expect(screen.getByText(digest.slice(7, 19))).toBeVisible();
    expect(screen.queryByText(digest)).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Copy ' + label + ' image digest' }));
    expect(await navigator.clipboard.readText()).toBe(digest);
  }
  const toggle = screen.getByRole('button', { name: 'Full digests' });
  expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await user.click(toggle);
  expect(toggle).toHaveAttribute('aria-expanded', 'true');
  expect(screen.getByText(currentDigest)).toBeVisible();
  expect(screen.getByText(remoteDigest)).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Copy available image digest' }));
  expect(await navigator.clipboard.readText()).toBe(remoteDigest);
  await user.click(details);
  expect(screen.queryByText(currentDigest)).toBeNull();
  expect(link).toBeVisible();
});

it('keeps digests usable without publisher versions and resets the disclosure on close', async () => {
  const user = userEvent.setup();
  const remoteDigest = 'sha256:' + 'b'.repeat(64);
  render(<ImageUpdate state={{ remoteDigest }} display="status" />);
  const trigger = screen.getByRole('button', { name: 'Update Available' });
  await user.click(trigger);
  expect(screen.getByText('Image changed · version unknown')).toBeVisible();
  expect(screen.getByText('Running').parentElement).toHaveTextContent('Unknown');
  expect(screen.queryByRole('button', { name: 'Copy running image digest' })).toBeNull();
  await user.keyboard('{ArrowDown}');
  await user.tab();
  await user.tab();
  expect(screen.getByRole('button', { name: 'Full digests' })).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(screen.getByText(remoteDigest)).toBeVisible();
  await user.keyboard('{Escape}');
  await user.click(trigger);
  expect(screen.getByRole('button', { name: 'Full digests' })).toHaveAttribute('aria-expanded', 'false');
});

it('groups identical builds under one release and lists every platform', async () => {
  const user = userEvent.setup();
  const imageDetails = [target, { ...target, architecture: 'amd64', variant: undefined }];
  render(<ImageUpdate state={{ imageDetails }} />);
  const trigger = screen.getByRole('button', { name: 'Image details' });
  await user.hover(trigger);
  expect(await screen.findByRole('dialog', { name: 'Image details' })).toBeVisible();
  expect(screen.getByText('linux/arm/v7')).toBeVisible();
  expect(screen.getByText('linux/amd64')).toBeVisible();
  expect(screen.getByRole('link', { name: 'owner/app · v1.2.0' })).toBeVisible();
  await user.unhover(trigger);
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(screen.getByRole('link', { name: 'View release' })).toBeVisible();
});

it.each([
  [undefined, '1.2.0', false, 'Unknown → 1.2.0'],
  ['1.2.0', undefined, false, '1.2.0 → Unknown'],
  [undefined, undefined, false, 'Image changed · version unknown'],
  ['1.2.0', '1.2.0', false, '1.2.0 · Image changed'],
  ['1.2.0', '1.2.0', true, '1.2.0 · Same version · image rebuilt'],
] as const)('summarizes %s to %s (rebuild %s)', (currentVersion, availableVersion, rebuilt, summary) => {
  const imageDetails = [{ ...target, currentVersion, availableVersion, rebuilt }];
  const { container } = render(<ImageUpdate state={{ imageDetails }} />);
  expect(container).toHaveTextContent(summary);
  if (!availableVersion || availableVersion === currentVersion) expect(screen.queryByRole('link')).toBeNull();
});

it.each(['inline', 'status'] as const)('separates mixed platforms and skips invalid links in %s', async (display) => {
  const user = userEvent.setup();
  const imageDetails = [
    { ...target, release: { ...release, url: 'https://other.invalid/release' } },
    {
      ...target,
      architecture: 'amd64',
      variant: undefined,
      currentVersion: '1.2.0-ls1',
      availableVersion: '1.2.0-ls2',
      release: undefined,
    },
  ];
  render(<ImageUpdate state={{ imageDetails }} display={display} />);
  if (display === 'status') await user.click(screen.getByRole('button', { name: 'Update Available' }));
  expect(screen.getByText('Image changed on 2 platforms')).toBeVisible();
  expect(screen.getByText('linux/amd64').parentElement).toHaveTextContent('1.2.0-ls1 → 1.2.0-ls2');
  expect(screen.getByText('linux/arm/v7').parentElement).toHaveTextContent('1.3.0 → 1.2.0');
  expect(screen.queryByRole('link')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Full digests' })).toBeNull();
});

it.each([
  ['1.2.0', '1.2.0', true],
  ['v1.2.0', '1.2.0', true],
  ['1.2.0', 'v1.2.0', true],
  ['1.2.0', 'v1.2.1', false],
  ['1.2.0', 'vv1.2.0', false],
  ['v1.3.0', 'v1.3.0', false],
] as const)('only links the release for the available version %s with tag %s', (availableVersion, tag, matches) => {
  const url = `https://github.com/owner/app/releases/tag/${tag}`;
  const imageDetails = [{ ...target, availableVersion, release: { ...release, tag, url } }];
  render(<ImageUpdate state={{ imageDetails }} />);
  const link = screen.queryByRole('link', { name: 'View release' });
  if (matches) expect(link).toHaveAttribute('href', url);
  else expect(link).toBeNull();
});

it('lets keyboard users enter and dismiss list details', async () => {
  const user = userEvent.setup();
  render(<ImageUpdate state={{ imageDetails: [target] }} display="status" />);
  await user.tab();
  const dialog = await screen.findByRole('dialog', { name: 'Update Available' });
  await user.keyboard('{ArrowDown}');
  expect(dialog).toHaveFocus();
  await user.tab();
  expect(screen.getByRole('link', { name: 'owner/app · v1.2.0' })).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(screen.getByRole('button', { name: 'Update Available' })).toHaveFocus();
});
