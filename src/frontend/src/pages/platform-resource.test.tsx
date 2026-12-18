import { PlatformType } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { screen } from '@testing-library/react';
import { Route, Routes } from 'react-router';
import { beforeEach, vi } from 'vitest';
import PlatformResourcePage from './platform-resource';

const mocks = vi.hoisted(() => ({
  usePlatformContext: vi.fn(),
}));

vi.mock('@/lib/context/app-context', () => ({ usePlatformContext: mocks.usePlatformContext }));
vi.mock('./resource-swarm', () => ({ default: () => <div>Swarm resource</div> }));
vi.mock('@/features', () => ({
  ResourceFormPages: { Platform: () => <div>Platform inventory tabs</div> },
}));
vi.mock('./resource-docker-info', () => ({ default: () => <div>Docker resource details</div> }));

describe('PlatformResourcePage', () => {
  beforeEach(() => mocks.usePlatformContext.mockReset());

  it('opens the platform tab layout from a Swarm inventory link', () => {
    mocks.usePlatformContext.mockReturnValue({
      currentPlatform: { type: PlatformType.DockerSwarm },
      isLoading: false,
    });

    renderPage('/platforms/swarm-1/nodes');

    expect(screen.getByText('Platform inventory tabs')).toBeVisible();
  });

  it('opens the platform tab layout from a Docker inventory link', () => {
    mocks.usePlatformContext.mockReturnValue({
      currentPlatform: { type: PlatformType.Docker },
      isLoading: false,
    });

    renderPage('/platforms/docker-1/networks');

    expect(screen.getByText('Platform inventory tabs')).toBeVisible();
  });

  it('keeps Docker network inventory available on a Swarm manager', () => {
    mocks.usePlatformContext.mockReturnValue({
      currentPlatform: { type: PlatformType.DockerSwarm },
      isLoading: false,
    });

    renderPage('/platforms/swarm-1/networks');

    expect(screen.getByText('Platform inventory tabs')).toBeVisible();
    expect(screen.queryByText('Swarm resource')).not.toBeInTheDocument();
  });

  it('keeps Swarm resource detail routing intact', () => {
    mocks.usePlatformContext.mockReturnValue({
      currentPlatform: { type: PlatformType.DockerSwarm },
      isLoading: false,
    });

    renderPage('/platforms/swarm-1/nodes/node-1');

    expect(screen.getByText('Swarm resource')).toBeVisible();
  });

  it('keeps Docker resource detail routing intact', () => {
    mocks.usePlatformContext.mockReturnValue({
      currentPlatform: { type: PlatformType.Docker },
      isLoading: false,
    });

    renderPage('/platforms/docker-1/containers/container-1');

    expect(screen.getByText('Docker resource details')).toBeVisible();
  });
});

const renderPage = (route: string) =>
  renderCitadel(
    <Routes>
      <Route path="/platforms/:platformId/:type/:resourceId?" element={<PlatformResourcePage />} />
    </Routes>,
    { route },
  );
