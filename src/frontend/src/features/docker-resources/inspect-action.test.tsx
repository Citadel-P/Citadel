import { screen } from '@testing-library/react';
import type { ImageView } from '@/api/generated/api.types';
import { renderCitadel, renderCitadelRoutes } from '@/test/render-citadel';
import { ImageGroupActions } from './images/actions';

vi.mock('@/lib/context/app-context', () => ({ usePlatformContext: () => ({ currentPlatform: { id: 'host' } }) }));

const Inspect = ImageGroupActions.inspect;
const image = {
  id: 'row-id',
  name: 'app',
  dockerNodeId: 'node/a+b',
  dockerImageId: 'sha256:0123456789abcdef',
  capabilities: { canInspect: true },
} as ImageView;

it('keeps the node and uses the shortened Docker ID when inspecting one image', async () => {
  const { user, router } = renderCitadelRoutes([
    { path: '/', element: <Inspect resources={[image]} /> },
    { path: '/platforms/:platformId/images/:id/', element: <p>Inspect</p> },
  ]);
  await user.click(screen.getByRole('button', { name: 'Inspect' }));
  expect(router.state.location.pathname).toBe('/platforms/host/images/0123456789ab/');
  expect(router.state.location.search).toBe('?dockerNodeId=node%2Fa%2Bb');
});

it('requires explicit image inspection permission and exactly one row', () => {
  renderCitadel(
    <>
      <Inspect resources={[]} />
      <Inspect resources={[image, image]} />
      <Inspect resources={[{ ...image, capabilities: null }]} />
    </>,
  );
  expect(screen.getAllByRole('button', { name: 'Inspect' })).toHaveLength(3);
  for (const button of screen.getAllByRole('button', { name: 'Inspect' })) expect(button).toBeDisabled();
});
