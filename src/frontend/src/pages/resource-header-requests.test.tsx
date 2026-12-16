import * as viewport from '@/hooks/use-mobile';
import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { resourceQueryKey } from '@/api/dispatch';
import type { AuthorizedProject, AuthorizedScript } from '@/api/generated/api.types';
import { ResourceDetailHeader } from '@/components/custom/resource-detail-header';
import { BuildInfoActions } from '@/features/builds/actions';
import { ScriptInfoActions } from '@/features/scripts/actions';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';

const resource = { id: 'one', name: 'Example', capabilities: { canRead: true } };

it.each([
  {
    path: 'scripts',
    key: 'listScripts',
    duplicate: <ScriptInfoActions.duplicate resource={resource as AuthorizedScript} />,
  },
  {
    path: 'buildProjects',
    key: 'listBuildProjects',
    duplicate: <BuildInfoActions.duplicate resource={resource as AuthorizedProject} />,
  },
] as const)(
  'toggles the header without refetching $path and still applies permission changes',
  async ({ path, key, duplicate }) => {
    localStorage.removeItem('resource-header-open');
    let canWrite = true;
    const list = vi.fn(() => HttpResponse.json({ capabilities: { canWrite } }));
    server.use(http.get('*/api/v1/' + path, list));
    const { user, queryClient } = renderCitadel(
      <ResourceDetailHeader icon={null} actions={null} secondaryActions={duplicate}>
        Example
      </ResourceDetailHeader>,
    );
    const button = (name: string) => screen.getByRole('button', { name });
    await waitFor(() => expect(button('Duplicate')).toBeEnabled());
    await user.click(button('Collapse resource header'));
    await user.click(button('More actions'));
    expect(button('Duplicate')).toBeEnabled();
    await user.click(button('Expand resource header'));
    expect(list).toHaveBeenCalledTimes(1);

    await user.click(button('Collapse resource header'));
    canWrite = false;
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: resourceQueryKey(key) });
    });
    await user.click(button('Expand resource header'));
    await waitFor(() => expect(button('Duplicate')).toBeDisabled());
    expect(list).toHaveBeenCalledTimes(2);
  },
);

it('starts resource headers compact on phones with a visible primary action and independent preferences', async () => {
  const mobile = vi.spyOn(viewport, 'useIsMobile').mockReturnValue(true);
  localStorage.removeItem('resource-mobile-header-open');
  localStorage.setItem('resource-header-open', 'false');
  const header = () => (
    <ResourceDetailHeader
      icon={null}
      actions={<button>Stop</button>}
      primaryAction={<button>Run</button>}
      description="Summary">
      Example
    </ResourceDetailHeader>
  );
  const { user, rerender } = renderCitadel(header());
  expect(screen.getByRole('button', { name: 'Run' })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Stop' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'More actions' }));
  expect(screen.getByRole('button', { name: 'Stop' })).toBeVisible();
  localStorage.setItem('resource-header-open', 'true');
  mobile.mockReturnValue(false);
  rerender(header());
  expect(screen.getByRole('button', { name: 'Collapse resource header' })).toBeVisible();
  mobile.mockReturnValue(true);
  rerender(header());
  expect(screen.getByRole('button', { name: 'More actions' })).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('button', { name: 'Stop' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Expand resource header' }));
  expect(localStorage.getItem('resource-mobile-header-open')).toBe('true');
  localStorage.setItem('resource-header-open', 'false');
  mobile.mockReturnValue(false);
  rerender(header());
  expect(screen.getByRole('button', { name: 'Expand resource header' })).toBeVisible();
  localStorage.removeItem('resource-mobile-header-open');
  localStorage.removeItem('resource-header-open');
});
