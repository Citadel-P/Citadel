import { screen, waitFor } from '@testing-library/react';
import type { ComponentProps } from 'react';
import { renderCitadel } from '@/test/render-citadel';
import { ImportDialog, type ImportRow } from './import-dialog';

function row(project: string, status: ImportRow['status'] = 'Ready'): ImportRow {
  return { directory: '/srv/apps/' + project, composePaths: ['compose.yaml'], project, status };
}

function setup(rows: ImportRow[], phase: ComponentProps<typeof ImportDialog>['phase'] = 'selection') {
  const props: ComponentProps<typeof ImportDialog> = {
    open: true,
    onClose: vi.fn(),
    platforms: [],
    platformId: 'homelab',
    onPlatform: vi.fn(),
    directories: ['/srv/apps'],
    rows,
    scanning: false,
    onRescan: vi.fn(),
    phase,
    onImport: vi.fn(),
    onRetry: vi.fn(),
  };
  return { ...renderCitadel(<ImportDialog {...props} />), props };
}

it('limits the header checkbox to this page and explicitly selects eligible matches across pages', async () => {
  const projects = Array.from({ length: 10 }, (_, index) => row('site-' + index));
  const draft = row('draft', 'Files only');
  const { user, props } = setup([
    ...projects,
    draft,
    row('blocked', 'Conflict'),
    row('bad', 'Invalid file'),
    row('owned', 'Already managed'),
  ]);
  const header = screen.getByRole('checkbox', { name: 'Select all eligible projects on this page' });
  await user.click(header);
  expect(screen.getByText('10 selected')).toBeVisible();
  await user.click(screen.getByRole('link', { name: 'Go to next page' }));
  expect(header).not.toBeChecked();
  expect(screen.getByRole('checkbox', { name: 'Select draft' })).not.toBeChecked();
  expect(screen.getByText('10 selected · 10 on other pages')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Select all 11 eligible' }));
  expect(header).toBeChecked();
  expect(screen.getByRole('checkbox', { name: 'Select draft' })).toBeChecked();
  expect(screen.queryByText('owned')).toBeNull();
  for (const project of ['blocked', 'bad'])
    expect(screen.getByRole('checkbox', { name: 'Select ' + project })).toBeDisabled();
  await user.click(header);
  expect(screen.getByText('10 selected · 10 on other pages')).toBeVisible();
  await user.click(header);
  await user.type(screen.getByRole('searchbox'), '/apps/site-4');
  await waitFor(() => expect(screen.queryByText('draft')).not.toBeInTheDocument());
  expect(screen.getByText('11 selected · 10 hidden by filters')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Import 11 Stacks' }));
  expect(props.onImport).toHaveBeenCalledWith([...projects, draft]);
});

it('hides managed projects before pagination and keeps them out of the import when shown', async () => {
  const managed = Array.from({ length: 10 }, (_, index) => row('owned-' + index, 'Already managed'));
  const web = row('web');
  const { user, props } = setup([...managed, web]);
  const showManaged = screen.getByRole('checkbox', { name: 'Show already managed (10)' });
  expect(showManaged).not.toBeChecked();
  expect(screen.queryByText('owned-0')).toBeNull();
  expect(screen.queryByRole('navigation', { name: 'Compose project pages' })).toBeNull();
  expect(screen.queryByRole('combobox', { name: 'Rows per page' })).toBeNull();
  await user.click(screen.getByRole('checkbox', { name: 'Select web' }));
  await user.click(showManaged);
  expect(screen.getByRole('checkbox', { name: 'Select owned-0' })).toBeDisabled();
  expect(screen.getByRole('checkbox', { name: /Select all eligible/ })).toBeDisabled();
  expect(screen.getByText('1 selected · 1 on other pages')).toBeVisible();
  await user.click(screen.getByRole('link', { name: 'Go to next page' }));
  await user.click(showManaged);
  expect(screen.getByRole('checkbox', { name: 'Select web' })).toBeChecked();
  await user.click(screen.getByRole('button', { name: 'Import 1 Stack' }));
  expect(props.onImport).toHaveBeenCalledWith([web]);
});

it('distinguishes all managed projects from managed search matches and an empty search', async () => {
  const { user, props, rerender } = setup([row('wiki', 'Already managed'), row('db', 'Already managed')]);
  expect(screen.getByText('All discovered projects are already managed by Citadel.')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Import Stacks' })).toBeDisabled();
  rerender(<ImportDialog {...props} rows={[...props.rows, row('web')]} />);
  await user.type(screen.getByRole('searchbox'), 'wiki');
  expect(await screen.findByText('All matching projects are already managed by Citadel.')).toBeVisible();
  await user.click(screen.getByRole('checkbox', { name: 'Show already managed (1)' }));
  expect(screen.getByText('wiki')).toBeVisible();
  expect(screen.queryByText('db')).toBeNull();
  await user.type(screen.getByRole('searchbox'), '-missing');
  expect(await screen.findByText('No matching projects.')).toBeVisible();
  expect(screen.queryByRole('checkbox', { name: /Show already managed/ })).toBeNull();
});

it('returns to page one on resize and keeps selections until explicitly cleared', async () => {
  const { user } = setup(Array.from({ length: 21 }, (_, index) => row('site-' + index)));
  const size = screen.getByRole('combobox', { name: 'Rows per page' });
  const resize = async (count: number) => {
    await user.click(size);
    await user.click(screen.getByRole('option', { name: count + ' per page' }));
  };
  expect(size).toHaveTextContent('10 per page');
  await user.click(screen.getByRole('link', { name: 'Go to next page' }));
  await user.click(screen.getByRole('checkbox', { name: 'Select site-10' }));
  await resize(20);
  expect(screen.getByText('site-0')).toBeVisible();
  expect(screen.getByRole('checkbox', { name: 'Select site-10' })).toBeChecked();
  expect(screen.getByRole('checkbox', { name: /Select all eligible/ })).toBePartiallyChecked();
  expect(screen.getByText('site-19')).toBeVisible();
  expect(screen.queryByText('site-20')).toBeNull();
  await resize(50);
  expect(screen.getByText('site-20')).toBeVisible();
  expect(screen.queryByRole('navigation', { name: 'Compose project pages' })).toBeNull();
  await resize(10);
  expect(screen.getByText('1 selected · 1 on other pages')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Clear selection' }));
  expect(screen.getByRole('button', { name: 'Import Stacks' })).toBeDisabled();
  await user.click(screen.getByRole('link', { name: 'Go to next page' }));
  expect(screen.getByRole('checkbox', { name: 'Select site-10' })).not.toBeChecked();
});

it('prevents submission while scanning and discards selection on rescan and platform change', async () => {
  const { user, props, rerender } = setup([row('web')]);
  await user.click(screen.getByRole('checkbox', { name: 'Select web' }));
  rerender(<ImportDialog {...props} scanning />);
  expect(screen.getByRole('button', { name: 'Import 1 Stack' })).toBeDisabled();
  rerender(<ImportDialog {...props} />);
  await user.click(screen.getByRole('button', { name: 'Rescan' }));
  expect(props.onRescan).toHaveBeenCalledOnce();
  expect(screen.getByRole('checkbox', { name: 'Select web' })).not.toBeChecked();
  await user.click(screen.getByRole('checkbox', { name: 'Select web' }));
  rerender(<ImportDialog {...props} platformId="other" />);
  expect(screen.getByRole('checkbox', { name: 'Select web' })).not.toBeChecked();
});

it('follows progress across pages until manual navigation, and allows backgrounding without resubmitting', async () => {
  const projects = Array.from({ length: 10 }, (_, index) => row('site-' + index, 'Imported'));
  const { user, props, rerender } = setup(
    [...projects, row('wiki', 'Importing'), row('photos', 'Pending')],
    'importing',
  );
  expect(screen.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '83');
  expect(screen.getByText('wiki')).toBeVisible();
  await user.click(screen.getByRole('link', { name: 'Go to previous page' }));
  rerender(<ImportDialog {...props} rows={[...projects, row('wiki', 'Failed'), row('photos', 'Importing')]} />);
  expect(screen.getByText('site-0')).toBeVisible();
  expect(screen.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '91');
  await user.click(screen.getByRole('button', { name: 'Run in background' }));
  expect(props.onClose).toHaveBeenCalledOnce();
  expect(props.onImport).not.toHaveBeenCalled();
});

it('links imported Stacks, exposes the failure reason and only retries confirmed failures', async () => {
  const failed = { ...row('db', 'Failed'), detail: 'Platform offline', retryable: true };
  const { user, props } = setup(
    [{ ...row('wiki', 'Imported'), stackId: 'wiki-id' }, failed, { ...row('uncertain', 'Failed'), retryable: false }],
    'results',
  );
  expect(screen.getByRole('link', { name: 'wiki' })).toHaveAttribute('href', '/stacks/edit/wiki-id/');
  await user.click(screen.getByRole('button', { name: 'Details for db' }));
  expect(screen.getByText(failed.detail)).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Retry' }));
  expect(props.onRetry).toHaveBeenCalledWith([failed]);
  await user.click(screen.getByRole('button', { name: 'Retry failed' }));
  expect(props.onRetry).toHaveBeenLastCalledWith([failed]);
});

it('matches only the chosen directory and its descendants and retains selections when narrowing the list', async () => {
  const local = row('web');
  const unrelated = { ...row('docs'), directory: '/srv/apps-old/docs' };
  const { user, props, rerender } = setup([local, unrelated]);
  rerender(<ImportDialog {...props} directories={['/srv/apps', '/srv/apps-old']} />);
  await user.click(screen.getByRole('checkbox', { name: 'Select docs' }));
  await user.click(screen.getByRole('combobox', { name: 'Project directories' }));
  await user.click(screen.getByRole('option', { name: '/srv/apps' }));
  expect(screen.queryByText('docs')).toBeNull();
  expect(screen.getByText('web')).toBeVisible();
  expect(screen.getByText('1 selected · 1 hidden by filters')).toBeVisible();
});
