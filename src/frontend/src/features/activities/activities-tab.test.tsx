import { screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { ActivityTaskSheet } from '@/features/alerters/alert-events/alert-task-sheet';
import { FakeWebSocket } from '@/test/fakes/websocket';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { ActivitiesTab } from './index';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({ value }: { value: string }) => <pre>{value}</pre>,
}));

it('uses only the layout activity sheet when switching configuration tabs on a resource', async () => {
  const activity = {
    id: 'apply',
    resourceId: 'web',
    resourceType: 'Deployment',
    resourceName: 'web',
    eventType: 'DeploymentApplied',
    actorType: 'User',
    actorName: 'Operator',
    createdAt: '2026-08-13T12:00:00Z',
    status: 'Success',
    info: {
      $type: 'DeploymentApplied',
      deployment: { spec: { image: 'web:v1', environmentVariables: ['APP=production'] } },
      result: { containerIds: ['web-container'] },
    },
  };
  server.use(
    http.get('*/api/v1/activities', () =>
      HttpResponse.json({ pagedResult: { items: [activity], page: 1, pageSize: 20, totalCount: 1 } }),
    ),
    http.get('*/api/v1/activities/apply', () => HttpResponse.json(activity)),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
  );
  const { user } = renderCitadel(
    <>
      <ActivityTaskSheet />
      <ActivitiesTab resourceId="web" resourceType="Deployment" />
    </>,
    { groups: { webSocketFactory: () => new FakeWebSocket().asWebSocket() } },
  );

  await user.click(await screen.findByRole('button', { name: 'Deployment Applied' }));
  await screen.findByRole('button', { name: 'Environment' });
  expect(screen.getAllByRole('dialog', { hidden: true })).toHaveLength(1);
  expect(screen.getByText(/web:v1/)).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Environment' }));
  expect(screen.getByText(/APP=production/)).toBeVisible();
  expect(screen.queryByText(/web:v1/)).toBeNull();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog', { hidden: true })).toBeNull();
});
