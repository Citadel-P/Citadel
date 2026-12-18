import { PlatformType, PlatformView } from '@/api/generated/api.types';
import { AppContext } from '@/lib/context/app-context';
import { renderCitadel } from '@/test/render-citadel';
import { screen } from '@testing-library/react';
import AddNetwork from './form';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: () => null,
  MonacoDiff: () => null,
}));

describe('AddNetwork', () => {
  it('defaults to a Swarm-scoped overlay network on a Swarm manager', () => {
    renderCitadel(
      <AppContext.Provider value={appContext(PlatformType.DockerSwarm)}>
        <AddNetwork mode="add" />
      </AppContext.Provider>,
    );

    expect(screen.getByRole('combobox', { name: 'Scope' })).toHaveTextContent('Swarm');
    expect(screen.getByRole('combobox', { name: 'Driver' })).toHaveTextContent('Overlay');
  });

  it('keeps both address families independent through edits and toggles', async () => {
    const { user } = renderCitadel(
      <AppContext.Provider value={appContext(PlatformType.Docker)}>
        <AddNetwork mode="add" />
      </AppContext.Provider>,
    );
    const ipv6 = screen.getByRole('switch', { name: 'Enable IPv6' });
    expect(screen.queryByRole('textbox', { name: 'IPv6 Subnet' })).not.toBeInTheDocument();
    await user.type(screen.getByRole('textbox', { name: 'IPv4 Subnet' }), '10.0.0.0/24');
    await user.click(ipv6);
    await user.type(screen.getByRole('textbox', { name: 'IPv6 Subnet' }), 'fd00::/64');
    await user.type(screen.getByRole('textbox', { name: 'IPv6 Gateway' }), 'fd00::1');
    await user.click(ipv6);
    expect(screen.getByRole('textbox', { name: 'IPv4 Subnet' })).toHaveValue('10.0.0.0/24');
    await user.click(ipv6);
    expect(screen.getByRole('textbox', { name: 'IPv6 Subnet' })).toHaveValue('fd00::/64');
    expect(screen.getByRole('textbox', { name: 'IPv6 Gateway' })).toHaveValue('fd00::1');
  });

  it('keeps standalone Docker networks local', () => {
    renderCitadel(
      <AppContext.Provider value={appContext(PlatformType.Docker)}>
        <AddNetwork mode="add" />
      </AppContext.Provider>,
    );

    expect(screen.queryByRole('combobox', { name: 'Scope' })).not.toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Driver' })).toHaveTextContent('Bridge');
  });
});

const appContext = (type: PlatformType) => ({
  isLoading: false,
  currentPlatform: { id: 'platform-1', type } as PlatformView,
  platforms: [],
  applicationInfo: undefined,
  unresolvedAlertCount: 0,
  liveAlertEvents: {},
  receivedAlertEventIds: [],
});
