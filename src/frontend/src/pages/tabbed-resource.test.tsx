import { act, screen } from '@testing-library/react';
import { PlatformContext } from '@/lib/context/app-context';
import { renderCitadelRoutes } from '@/test/render-citadel';
import { TabbedResourceView } from './tabbed-resource';

it('adds one history entry per tab change and supports Back', async () => {
  const { user, router } = renderCitadelRoutes(
    [
      {
        path: '/access/:tab',
        element: (
          <PlatformContext value={{ isLoading: false, currentPlatform: undefined }}>
            <TabbedResourceView
              type="Access"
              showTaskSheet={false}
              Components={{
                header: { showSearch: false, showAdd: false },
                Tabs: [
                  { label: 'Users', slug: 'users', Content: () => null },
                  {
                    label: 'Teams',
                    slug: 'teams',
                    Header: { showAdd: true, addButtonTitle: 'Add Team' },
                    Content: () => null,
                  },
                ],
              }}
            />
          </PlatformContext>
        ),
      },
    ],
    { route: '/access/users' },
  );
  const teams = screen.getByRole('tab', { name: 'Teams' });
  await user.tab();
  await user.keyboard('{ArrowRight}');
  expect(teams).toHaveFocus();
  expect(router.state.location.pathname).toBe('/access/users');
  await user.click(teams);
  expect(screen.getByRole('button', { name: 'Add Team' })).toBeVisible();
  expect(router.state.location.pathname).toBe('/access/teams');
  await act(() => router.navigate(-1));
  expect(router.state.location.pathname).toBe('/access/users');
  expect(screen.queryByRole('button', { name: 'Add Team' })).not.toBeInTheDocument();
  expect(screen.getByRole('tab', { name: 'Users' })).toHaveAttribute('aria-selected', 'true');
});
