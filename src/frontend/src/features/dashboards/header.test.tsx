import { screen } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import { DashboardHeader } from './header';
import * as mobile from '@/hooks/use-mobile';

it('starts compact on phones and remembers explicit expansion separately from desktop', async () => {
  const viewport = vi.spyOn(mobile, 'useIsMobile').mockReturnValue(true);
  localStorage.removeItem('dashboard-mobile-header-open');
  localStorage.setItem('resource-header-open', 'false');
  const header = <DashboardHeader name="Overview" id="1" description="Summary" badge={null} edit={vi.fn()} />;
  const first = renderCitadel(header);
  await first.user.click(screen.getByRole('button', { name: 'More actions' }));
  expect(screen.getByRole('button', { name: 'Edit dashboard' })).toBeVisible();
  await first.user.click(screen.getByRole('button', { name: 'Expand resource header' }));
  first.unmount();
  const next = renderCitadel(header);
  expect(screen.getByRole('button', { name: 'Collapse resource header' })).toBeVisible();
  next.unmount();
  viewport.mockReturnValue(false);
  renderCitadel(header);
  expect(screen.getByRole('button', { name: 'Expand resource header' })).toBeVisible();
  localStorage.removeItem('dashboard-mobile-header-open');
  localStorage.removeItem('resource-header-open');
});
