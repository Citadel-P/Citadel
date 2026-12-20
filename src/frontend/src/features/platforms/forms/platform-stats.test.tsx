import { createPlatform as platformDefaults } from '@/test/factories/resources';
import { renderCitadel } from '@/test/render-citadel';
import { PlatformConnectorType, PlatformStatus, PlatformType, PlatformView } from '@/api/generated/api.types';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { useRead } from '@/lib/hooks';
import { getCurrentDiskUsage } from '../platform-series';
import { formatPlatformConnector, PlatformHostSummary } from './platform-host-summary';
import { DiskUsageChart, normalizePlatformStats, PlatformStatsTab } from './platform-stats';

vi.mock('@/lib/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/hooks')>()),
  useRead: vi.fn(),
}));

// Preserve the card and summary rendering without depending on SVG layout in jsdom.
vi.mock('@/components/ui/chart', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/components/ui/chart')>()),
  ChartContainer: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}));
vi.mock('recharts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('recharts')>()),
  AreaChart: ({ data }: { data: unknown[] }) => <div data-testid="chart" data-samples={JSON.stringify(data)} />,
}));

describe('platform current statistics', () => {
  const historical = {
    created: 60,
    cpuUsage: 0.51,
    memoryUsage: 4.5,
    rxBytes: 10,
    txBytes: 20,
    diskUsage: null,
    diskUsedBytes: null,
    diskTotalBytes: null,
  };
  const current = { ...historical, created: 95, cpuUsage: 14.33 / 12, memoryUsage: 5 };
  const platform = {
    ...platformDefaults(),
    id: 'platform-1',
    status: PlatformStatus.Online,
    memTotal: 16 * 1024 ** 3,
    stats: [current],
  };

  afterEach(() => vi.restoreAllMocks());
  beforeEach(() => {
    localStorage.clear();
    vi.spyOn(Date, 'now').mockReturnValue(120_000);
    vi.mocked(useRead).mockReturnValue({
      data: { data: { stats: [historical] } },
      isLoading: false,
    } as ReturnType<typeof useRead>);
  });

  it('updates the header meters from the newest container sample without reading history', () => {
    const { rerender } = render(<PlatformHostSummary platform={{ ...platform, stats: [current, historical] }} />);
    const cpu = screen.getByRole('meter', { name: 'Container CPU usage' });
    const memory = screen.getByRole('meter', { name: 'Container memory usage' });
    expect(cpu).toHaveAttribute('aria-valuetext', '1.19% used');
    expect(memory).toHaveAttribute('aria-valuenow', '5');
    expect(screen.getByText('16 GB')).toBeVisible();

    rerender(
      <PlatformHostSummary platform={{ ...platform, stats: [{ ...current, cpuUsage: 0, memoryUsage: 100 }] }} />,
    );
    expect(cpu).toHaveAttribute('aria-valuenow', '0');
    expect(memory).toHaveAttribute('aria-valuenow', '100');
    expect(screen.getByText('0%')).toBeVisible();
    expect(screen.getByText('100.00%')).toBeVisible();
    expect(useRead).not.toHaveBeenCalled();
  });

  it('keeps capacity visible and omits unavailable, invalid or offline readings', () => {
    const { rerender } = render(
      <PlatformHostSummary platform={{ ...platform, stats: [{ ...current, cpuUsage: null }] }} />,
    );
    expect(screen.queryByRole('meter', { name: 'Container CPU usage' })).not.toBeInTheDocument();
    expect(screen.getByRole('meter', { name: 'Container memory usage' })).toBeVisible();

    rerender(
      <PlatformHostSummary platform={{ ...platform, stats: [{ ...current, cpuUsage: -1, memoryUsage: 101 }] }} />,
    );
    expect(screen.queryByRole('meter')).not.toBeInTheDocument();
    rerender(<PlatformHostSummary platform={{ ...platform, status: PlatformStatus.Offline }} />);
    expect(screen.queryByRole('meter')).not.toBeInTheDocument();
    expect(screen.getByText('1 core')).toBeVisible();
    expect(screen.getByText('16 GB')).toBeVisible();
  });

  it('shows the latest CPU and memory on opening the tab, before any realtime update', () => {
    render(<PlatformStatsTab platform={platform} />);

    expect(screen.queryByText('Live')).not.toBeInTheDocument();
    expect(screen.getAllByText('Current')[0].nextElementSibling).toHaveTextContent('1.19%');
    expect(screen.getByText('Average').nextElementSibling).toHaveTextContent('0.85%');
    expect(screen.getByText('Peak').nextElementSibling).toHaveTextContent('1.19%');
    expect(screen.getByText('5.00%')).toBeVisible();
    expect(screen.getByText('819.2 MB')).toBeVisible();
    expect(screen.queryByText('0.51%')).not.toBeInTheDocument();
    const samples = JSON.parse(screen.getAllByTestId('chart')[0].getAttribute('data-samples')!);
    expect(samples.map((sample: { created: number }) => sample.created)).toEqual([60, 90, 95]);
    expect(samples[1]).toEqual({ created: 90 });
  });

  it('updates live readings and discards the previous platform samples when switching platforms', () => {
    const { rerender } = render(<PlatformStatsTab platform={platform} />);
    rerender(<PlatformStatsTab platform={{ ...platform, stats: [{ ...current, created: 110, cpuUsage: 2 }] }} />);
    expect(screen.getAllByText('Current')[0].nextElementSibling).toHaveTextContent('2.00%');

    rerender(
      <PlatformStatsTab
        platform={{ ...platform, id: 'platform-2', stats: [{ ...current, created: 120, cpuUsage: 3 }] }}
      />,
    );
    expect(screen.getAllByText('Current')[0].nextElementSibling).toHaveTextContent('3.00%');
    const samples = JSON.parse(screen.getAllByTestId('chart')[0].getAttribute('data-samples')!);
    expect(samples.map((sample: { created: number }) => sample.created)).toEqual([60, 90, 120]);
    expect(samples[1]).toEqual({ created: 90 });
  });

  it('freezes disk capacity with the other charts and resumes with the latest host reading', () => {
    const disk = { ...current, diskUsedBytes: 75, diskTotalBytes: 100, diskUsage: 75 };
    const { rerender } = render(<PlatformStatsTab platform={{ ...platform, stats: [disk] }} />);
    fireEvent.click(screen.getByRole('button', { name: 'Pause charts' }));
    fireEvent.click(screen.getByRole('button', { name: 'Expand Disk Usage' }));
    rerender(
      <PlatformStatsTab
        platform={{ ...platform, stats: [{ ...disk, created: 110, diskUsedBytes: 80, diskUsage: 80 }] }}
      />,
    );
    expect(screen.queryByText('CPU Usage')).not.toBeInTheDocument();
    expect(screen.getByText('Latest').nextElementSibling).toHaveTextContent('75.00%');
    expect(screen.getByText('Available').nextElementSibling).toHaveTextContent('25 B');
    fireEvent.click(screen.getByRole('button', { name: 'Resume charts' }));
    expect(screen.getByText('Current').nextElementSibling).toHaveTextContent('80.00%');
    expect(screen.getByText('Available').nextElementSibling).toHaveTextContent('20 B');
    fireEvent.click(screen.getByRole('button', { name: 'Collapse Disk Usage' }));
    expect(screen.getByText('CPU Usage')).toBeVisible();
    expect(screen.queryByText(/First sample/)).not.toBeInTheDocument();
  });

  it('averages live chart observations while keeping the current usage instantaneous', () => {
    const { rerender } = render(
      <PlatformStatsTab platform={{ ...platform, stats: [{ ...current, created: 110, cpuUsage: 28 }] }} />,
    );
    rerender(<PlatformStatsTab platform={{ ...platform, stats: [{ ...current, created: 115, cpuUsage: 2 }] }} />);
    expect(screen.getAllByText('Current')[0].nextElementSibling).toHaveTextContent('2.00%');
    const samples = JSON.parse(screen.getAllByTestId('chart')[0].getAttribute('data-samples')!);
    expect(samples.at(-1).cpuUsage).toBe(15);
  });

  it('shows Swarm node-only I/O buckets without manufacturing host usage', () => {
    vi.mocked(useRead).mockReturnValue({
      data: {
        data: {
          stats: [
            historical,
            {
              ...historical,
              created: 110,
              cpuUsage: null,
              memoryUsage: null,
              rxBytes: null,
              txBytes: null,
              rxBytesDelta: 80,
              txBytesDelta: 40,
              rxBytesPerSecond: 8,
              txBytesPerSecond: 4,
            },
          ],
        },
      },
      isLoading: false,
    } as ReturnType<typeof useRead>);
    render(<PlatformStatsTab platform={{ ...platform, type: PlatformType.DockerSwarm, stats: [] }} />);
    expect(screen.getByText(/Swarm nodes reporting through node Agents/)).toBeVisible();
    const samples = JSON.parse(screen.getAllByTestId('chart')[0].getAttribute('data-samples')!);
    expect(samples.at(-1)).toMatchObject({ created: 110, cpuUsage: null, memoryUsage: null });
    expect(screen.getByText('80 B total')).toBeVisible();
    expect(screen.getByText('8 B/s')).toBeVisible();
  });

  it('uses period totals and throughput for network and disk I/O instead of lifetime counters', () => {
    vi.mocked(useRead).mockReturnValue({
      data: {
        data: {
          stats: [
            { ...historical, rxBytes: 9000000, rxBytesDelta: null, txBytesDelta: null },
            {
              ...historical,
              created: 70,
              rxBytes: 100,
              rxBytesDelta: 40,
              txBytesDelta: 20,
              rxBytesPerSecond: 4,
              txBytesPerSecond: 2,
              blockReadBytes: 1000,
              blockWriteBytes: 2000,
              blockReadBytesDelta: 60,
              blockWriteBytesDelta: 80,
              blockReadBytesPerSecond: 6,
              blockWriteBytesPerSecond: 8,
            },
          ],
        },
      },
      isLoading: false,
    } as ReturnType<typeof useRead>);
    render(<PlatformStatsTab platform={{ ...platform, stats: [] }} />);
    const network = screen.getByText('Network Usage').closest('[data-slot="card"]')! as HTMLElement;
    const disk = screen.getByText('Disk I/O').closest('[data-slot="card"]')! as HTMLElement;
    expect(within(network).getByRole('radio', { name: 'Throughput' })).toBeChecked();
    expect(within(disk).getByRole('radio', { name: 'Throughput' })).toBeChecked();
    expect(within(network).getByText('40 B total')).toBeVisible();
    expect(within(disk).getByText('60 B total')).toBeVisible();
    fireEvent.click(within(network).getByRole('radio', { name: 'Accumulated' }));
    fireEvent.click(within(disk).getByRole('radio', { name: 'Accumulated' }));
    expect(within(network).getByText('40 B')).toBeVisible();
    expect(within(disk).getByText('60 B')).toBeVisible();
    expect(within(network).getByRole('radio', { name: 'Accumulated' })).toBeChecked();
    expect(within(disk).getByRole('radio', { name: 'Accumulated' })).toBeChecked();
    fireEvent.click(within(network).getByRole('radio', { name: 'Throughput' }));
    const data = JSON.parse(within(network).getByTestId('chart').getAttribute('data-samples')!);
    expect(data.find((point: { created: number }) => point.created === 70).rxBytes).toBe(4);
    expect(within(disk).getByRole('radio', { name: 'Accumulated' })).toBeChecked();
    fireEvent.click(within(disk).getByRole('radio', { name: 'Throughput' }));
    expect(within(disk).getByRole('radio', { name: 'Throughput' })).toBeChecked();
    const diskData = JSON.parse(within(disk).getByTestId('chart').getAttribute('data-samples')!);
    expect(diskData.find((point: { created: number }) => point.created === 70).blockReadBytes).toBe(6);
    expect(within(network).getByText('40 B total')).toBeVisible();
  });

  it('ignores current chart samples without a valid timestamp', () => {
    render(<PlatformStatsTab platform={{ ...platform, stats: [{ ...current, created: 0 }] }} />);
    const samples = JSON.parse(screen.getAllByTestId('chart')[0].getAttribute('data-samples')!);
    expect(samples.map((sample: { created: number }) => sample.created)).toEqual([60]);
  });

  it('does not present history as a current reading when the current sample is unavailable or offline', () => {
    const { rerender } = render(<PlatformStatsTab platform={{ ...platform, stats: [] }} />);
    expect(screen.getByText('No live data')).toBeVisible();
    expect(screen.queryByText('Current')).not.toBeInTheDocument();
    expect(screen.getAllByText('Latest')[0].nextElementSibling).toHaveTextContent('-');
    expect(screen.getByText('Average').nextElementSibling).toHaveTextContent('0.51%');
    expect(screen.queryByText('4.50%')).not.toBeInTheDocument();

    rerender(<PlatformStatsTab platform={{ ...platform, status: PlatformStatus.Offline }} />);
    expect(screen.queryByText('Current')).not.toBeInTheDocument();
    expect(screen.getAllByText('Latest')[0].nextElementSibling).toHaveTextContent('-');
    expect(screen.queryByText('819.2 MB')).not.toBeInTheDocument();
  });
});

describe('platform header host updates', () => {
  it.each([
    [PlatformStatus.Online, null, 'No package check has been recorded'],
    [PlatformStatus.Online, { checking: false, unavailable: true, total: 0 }, 'The PackageKit check failed'],
    [PlatformStatus.Offline, null, 'The host is offline'],
  ] as const)('explains unavailable updates on focus for %s with %j', async (status, hostUpdates, reason) => {
    const platform = platformDefaults({ status, platformDescriptor: { $type: 'Docker', hostUpdates } });
    const { user } = renderCitadel(<PlatformHostSummary platform={platform} />);
    const link = screen.getByRole('link', { name: 'Unavailable' });
    expect(link).toHaveAttribute('href', '/platforms/edit/platform-1#security');
    await user.tab();
    expect(link).toHaveFocus();
    expect(await screen.findByRole('tooltip')).toHaveTextContent(reason);
  });

  it('distinguishes a previous result from missing data and keeps Swarm updates per node', () => {
    const platform = platformDefaults({
      status: PlatformStatus.Offline,
      platformDescriptor: {
        $type: 'Docker',
        hostUpdates: { checking: false, unavailable: true, total: 0, queriedAt: '2026-01-01T00:00:00Z' },
      },
    });
    const { rerender } = renderCitadel(<PlatformHostSummary platform={platform} />);
    expect(screen.getByRole('link', { name: 'Last known' })).toBeVisible();
    rerender(<PlatformHostSummary platform={platformDefaults({ platformDescriptor: { $type: 'DockerSwarm' } })} />);
    expect(screen.getByRole('link', { name: 'View node updates' })).toHaveAttribute(
      'href',
      '/platforms/edit/platform-1#security',
    );
    rerender(<PlatformHostSummary platform={platformDefaults()} />);
    expect(screen.queryByText('Host updates')).not.toBeInTheDocument();
  });
});

describe('platform disk statistics', () => {
  it('describes the connector without presenting a local Core version as an agent', () => {
    expect(
      formatPlatformConnector({
        connectorType: PlatformConnectorType.Local,
        agentVersion: '1.0',
      } as PlatformView),
    ).toBe('Local');
    expect(
      formatPlatformConnector({
        connectorType: PlatformConnectorType.Agent,
        agentVersion: '1.0.0',
      } as PlatformView),
    ).toBe('Agent v1.0.0');
    expect(
      formatPlatformConnector({
        connectorType: PlatformConnectorType.EdgeAgent,
        agentVersion: null,
      } as PlatformView),
    ).toBe('Edge agent');
  });

  it('preserves unavailable disk values while retaining valid zeroes', () => {
    const stats = normalizePlatformStats([
      {
        created: 1,
        rxBytes: 0,
        txBytes: 0,
        cpuUsage: 0,
        memoryUsage: 0,
        diskUsedBytes: null,
        diskTotalBytes: null,
        diskUsage: null,
      },
      {
        created: 2,
        rxBytes: 0,
        txBytes: 0,
        cpuUsage: 0,
        memoryUsage: 0,
        diskUsedBytes: 0,
        diskTotalBytes: 100,
        diskUsage: 0,
      },
    ]);

    expect(stats[0]).toMatchObject({
      diskUsedBytes: null,
      diskTotalBytes: null,
      diskUsage: null,
    });
    expect(stats[1]).toMatchObject({
      diskUsedBytes: 0,
      diskTotalBytes: 100,
      diskUsage: 0,
    });
  });

  it('does not fall back to an older disk sample when the newest is unavailable', () => {
    const platform = {
      ...platformDefaults(),
      status: PlatformStatus.Online,
      stats: [
        {
          created: 2,
          rxBytes: 0,
          txBytes: 0,
          cpuUsage: 0,
          memoryUsage: 0,
          diskUsedBytes: null,
          diskTotalBytes: null,
          diskUsage: null,
        },
        {
          created: 1,
          rxBytes: 0,
          txBytes: 0,
          cpuUsage: 0,
          memoryUsage: 0,
          diskUsedBytes: 75,
          diskTotalBytes: 100,
          diskUsage: 75,
        },
      ],
    } as PlatformView;

    expect(getCurrentDiskUsage(platform)).toBeNull();
  });

  it('treats out-of-range disk percentages as unavailable', () => {
    const [normalized] = normalizePlatformStats([
      {
        created: 1,
        rxBytes: 0,
        txBytes: 0,
        cpuUsage: 0,
        memoryUsage: 0,
        diskUsedBytes: 75,
        diskTotalBytes: 100,
        diskUsage: 101,
      },
    ]);
    const platform = {
      ...platformDefaults(),
      status: PlatformStatus.Online,
      stats: [
        {
          created: 1,
          rxBytes: 0,
          txBytes: 0,
          cpuUsage: 0,
          memoryUsage: 0,
          diskUsedBytes: 75,
          diskTotalBytes: 100,
          diskUsage: -1,
        },
      ],
    } as PlatformView;

    expect(normalized.diskUsage).toBeNull();
    expect(normalized.diskUsedBytes).toBeNull();
    expect(normalized.diskTotalBytes).toBeNull();
    expect(getCurrentDiskUsage(platform)).toBeNull();
  });

  it('derives available bytes from the newest complete sample', () => {
    const platform = {
      ...platformDefaults(),
      status: PlatformStatus.Online,
      stats: [
        {
          created: 2,
          rxBytes: 0,
          txBytes: 0,
          cpuUsage: 0,
          memoryUsage: 0,
          diskUsedBytes: 75,
          diskTotalBytes: 100,
          diskUsage: 75,
        },
      ],
    } as PlatformView;

    expect(getCurrentDiskUsage(platform)).toEqual({
      usagePercent: 75,
      usedBytes: 75,
      totalBytes: 100,
      availableBytes: 25,
    });
  });

  it('renders the host details with current disk capacity and its filesystem tooltip', () => {
    const platform = {
      ...platformDefaults(),
      id: 'platform-1',
      cpuCount: 12,
      memTotal: 16 * 1024 ** 3,
      connectorType: PlatformConnectorType.Local,
      serverVersion: '29.7.2',
      status: PlatformStatus.Online,
      stats: [
        {
          created: 2,
          rxBytes: 0,
          txBytes: 0,
          cpuUsage: 0,
          memoryUsage: 0,
          diskUsedBytes: 75,
          diskTotalBytes: 100,
          diskUsage: 75,
        },
      ],
    } as PlatformView;

    const { rerender } = render(<PlatformHostSummary platform={platform} />);

    expect(screen.getByText('12 cores')).toBeVisible();
    expect(screen.getByText('16 GB')).toBeVisible();
    expect(screen.getByText('Local')).toBeVisible();
    expect(screen.getByText('29.7.2')).toBeVisible();
    expect(screen.getByText('75 B / 100 B')).toBeVisible();
    expect(screen.getByText('75.00%')).toBeVisible();
    expect(screen.getByRole('meter', { name: 'Docker storage filesystem usage' })).toHaveAttribute(
      'aria-valuenow',
      '75',
    );
    expect(screen.getByText('75 B / 100 B').closest('[title]')).toHaveAttribute(
      'title',
      'Docker storage filesystem, 75.00% used',
    );

    rerender(<PlatformHostSummary platform={{ ...platform, status: PlatformStatus.Offline }} />);
    expect(screen.getByText('Not available')).toBeVisible();
    expect(screen.queryByText('75 B / 100 B')).not.toBeInTheDocument();
    expect(screen.queryByRole('meter')).not.toBeInTheDocument();
    expect(screen.queryByText('75.00%')).not.toBeInTheDocument();

    const empty = { ...platform.stats![0], diskUsage: 0, diskUsedBytes: 0 };
    rerender(<PlatformHostSummary platform={{ ...platform, stats: [empty] }} />);
    expect(screen.getByRole('meter', { name: 'Docker storage filesystem usage' })).toHaveAttribute(
      'aria-valuenow',
      '0',
    );
    expect(screen.getAllByRole('meter')).toHaveLength(3);
    expect(within(screen.getByText('Disk')).getByText('0%')).toBeVisible();
  });

  it('does not report valid current metrics as unavailable while history is empty', () => {
    const platform = {
      ...platformDefaults(),
      status: PlatformStatus.Online,
      stats: [
        {
          created: 2,
          rxBytes: 0,
          txBytes: 0,
          cpuUsage: 0,
          memoryUsage: 0,
          diskUsedBytes: 75,
          diskTotalBytes: 100,
          diskUsage: 75,
        },
      ],
    } as PlatformView;

    render(
      <DiskUsageChart
        platform={platform}
        stats={[]}
        isLoading={false}
        panel={{ syncId: 'test', expanded: false, onToggle: vi.fn(), historical: false, domain: { from: 1, to: 2 } }}
      />,
    );

    expect(screen.getByText('No historical disk readings yet.')).toBeVisible();
    expect(screen.queryByText('Disk metrics unavailable')).not.toBeInTheDocument();
  });
});
