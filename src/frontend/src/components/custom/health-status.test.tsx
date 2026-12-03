import { renderCitadel } from '@/test/render-citadel';
import { screen } from '@testing-library/react';
import { HealthCard } from './health-card';
import { ContainerHealthStatus as Status } from '@/api/generated/api.types';
import { HealthIcon, healthLabels, healthPlaceholder } from './health-status';

const card = (status: Status | 'Partial') => (
  <HealthCard
    title="Container health"
    resourceName="web"
    triggerLabel={`Health: ${healthLabels[status]}`}
    trigger={<HealthIcon status={status} />}
    placeholder={healthPlaceholder(status)}
    status={null}
    summary="Summary"
    renderDetails={() => 'History'}
  />
);

it.each([Status.NoCheck, Status.Disabled, Status.NotRunning])(
  'shows %s as a dash that opens no card',
  async (status) => {
    const { user } = renderCitadel(card(status));
    const dash = screen.getByTitle(healthLabels[status]);

    expect(dash).toHaveTextContent('-');
    expect(screen.queryByRole('button')).not.toBeInTheDocument();
    await user.hover(dash);
    expect(screen.queryByText('Summary')).not.toBeInTheDocument();
  },
);

it.each([Status.Healthy, Status.Unhealthy, Status.Starting, Status.Unknown, 'Partial'] as const)(
  'opens the card for %s',
  async (status) => {
    const { user } = renderCitadel(card(status));

    await user.hover(screen.getByRole('button', { name: `Health: ${healthLabels[status]}` }));
    expect(await screen.findByText('Summary')).toBeVisible();
  },
);

it('keeps open details when the container stops', async (): Promise<void> => {
  const { user, rerender } = renderCitadel(card(Status.Healthy));
  await user.click(screen.getByRole('button', { name: 'Health: Healthy' }));
  await user.click(screen.getByRole('button', { name: 'View details' }));
  expect(await screen.findByText('History')).toBeVisible();

  rerender(card(Status.NotRunning));
  expect(screen.getByText('History')).toBeVisible();

  await user.click(screen.getByRole('button', { name: 'Close' }));
  expect(await screen.findByTitle('Not running')).toHaveTextContent('-');
});

it('tells unhealthy from healthy by shape as well as color', () => {
  const shapeFor = (status: Status) => {
    const { container, unmount } = renderCitadel(<HealthIcon status={status} />);
    const shape = container.querySelector('svg')?.innerHTML;
    unmount();
    return shape;
  };
  expect(shapeFor(Status.Unhealthy)).not.toBe(shapeFor(Status.Healthy));
});
