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
