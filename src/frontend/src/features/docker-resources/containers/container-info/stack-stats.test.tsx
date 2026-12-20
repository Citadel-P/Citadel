import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { ContainerStateStatus, type ContainerRuntimeView, type ContainerStatView } from '@/api/generated/api.types';
import { useRead } from '@/lib/hooks';
import { buildServiceSeries, StackStats } from './stack-stats';

vi.mock('@/lib/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/hooks')>()),
  useRead: vi.fn(),
}));
vi.mock('@/components/ui/chart', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/components/ui/chart')>()),
  ChartContainer: ({ children }: { children: React.ReactNode }) => <div>{children}</div>,
}));
vi.mock('recharts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('recharts')>()),
  AreaChart: ({ data }: { data: unknown[] }) => <div data-testid="chart" data-samples={JSON.stringify(data)} />,
}));
const sample = (created: number, cpuUsage: number): ContainerStatView => ({
  containerId: 'projection',
  created,
  cpuUsage,
  memoryActive: 100,
  memoryCache: 2,
  memoryLimit: 200,
  rxBytes: 3,
  txBytes: 4,
});
const container = (id: string) => ({ id, name: id, state: ContainerStateStatus.Running }) as ContainerRuntimeView;

beforeEach(() => localStorage.clear());

it('keeps service history after containers disappear and sums live replicas once', () => {
  const history = [{ serviceName: 'web', containerIds: ['new', 'replica'], stats: [sample(101, 5), sample(111, 30)] }];
  const series = buildServiceSeries(
    history,
    [container('new'), container('replica')],
    {
      new: [sample(121, 10), sample(129, 20)],
      replica: [{ ...sample(125, 50), blockReadBytesDelta: 4096, blockReadBytesPerSecond: 1024 }],
    },
    10,
  );
  expect(series).toHaveLength(1);
  expect(series[0].name).toBe('web');
  expect(series[0].stats.map((s) => [s.created, s.cpuUsage])).toEqual([
    [100, 5],
    [110, 30],
    [120, 65],
  ]);
  expect(series[0].stats.at(-1)).toMatchObject({
    blockReadBytesDelta: 4096,
    blockReadBytesPerSecond: 1024,
    blockWriteBytesDelta: null,
  });
  expect(buildServiceSeries(history, [], {}, 10)[0].stats).toEqual(history[0].stats);
  expect(buildServiceSeries([], [container('unmapped')], { unmapped: [sample(111, 999)] }, 10)).toEqual([]);
});

it('shows retained services with no current containers and refreshes membership on replacement', async () => {
  const now = Math.floor(Date.now() / 1000);
  const refetch = vi.fn();
  vi.mocked(useRead).mockReturnValue({
    data: {
      data: {
        services: [
          {
            serviceName: 'web',
            containerIds: [],
            stats: [{ ...sample(now - 60, 10), rxBytesPerSecond: 128, rxBytesDelta: 1280 }],
          },
          { serviceName: 'db', containerIds: [], stats: [sample(now - 60, 20)] },
        ],
      },
    },
    isLoading: false,
    refetch,
  } as unknown as ReturnType<typeof useRead>);
  const { rerender } = render(<StackStats stackId="stack" containers={[]} />);
  expect(screen.getAllByText('All services')).toHaveLength(4);
  expect(screen.getAllByTestId('chart')).toHaveLength(3);
  expect(refetch).not.toHaveBeenCalled();
  const user = userEvent.setup();
  await user.click(screen.getByRole('combobox', { name: 'Memory Usage service filter' }));
  expect(screen.getByRole('option', { name: 'web' })).toBeVisible();
  expect(screen.getByRole('option', { name: 'db' })).toBeVisible();
  await user.keyboard('{Escape}');
  rerender(<StackStats stackId="stack" containers={[container('replacement')]} />);
  expect(refetch).toHaveBeenCalledTimes(1);
  rerender(
    <StackStats stackId="stack" containers={[{ ...container('replacement'), containerStat: sample(now, 10) }]} />,
  );
  expect(refetch).toHaveBeenCalledTimes(1);
});

it('shows disk traffic and throughput for the whole stack or a selected service', async () => {
  const now = Math.floor(Date.now() / 1000);
  const kib = 1024;
  vi.mocked(useRead).mockReturnValue({
    data: {
      data: {
        services: [
          {
            serviceName: 'web',
            containerIds: [],
            stats: [{ ...sample(now - 60, 10), blockReadBytesDelta: 30 * kib, blockReadBytesPerSecond: 3 * kib }],
          },
          {
            serviceName: 'db',
            containerIds: [],
            stats: [
              {
                ...sample(now - 60, 20),
                blockReadBytesDelta: 20 * kib,
                blockWriteBytesDelta: 10 * kib,
                blockReadBytesPerSecond: 2 * kib,
                blockWriteBytesPerSecond: kib,
              },
            ],
          },
          { serviceName: 'cache', containerIds: [], stats: [sample(now - 60, 5)] },
        ],
      },
    },
    isLoading: false,
    refetch: vi.fn(),
  } as unknown as ReturnType<typeof useRead>);
  render(<StackStats stackId="stack" containers={[]} />);

  const disk = within(screen.getByText('Disk I/O').closest<HTMLElement>('[data-slot="card"]')!);
  const data = () => JSON.parse(disk.getByTestId('chart').getAttribute('data-samples')!).at(-1);
  expect(disk.getByRole('radio', { name: 'Throughput' })).toBeChecked();
  expect(data()).toMatchObject({ blockReadBytes: 5 * kib, blockWriteBytes: kib });
  expect(disk.getByText('50 kB total')).toBeVisible();
  const user = userEvent.setup();
  await user.click(disk.getByRole('radio', { name: 'Accumulated' }));
  expect(data()).toMatchObject({ blockReadBytes: 50 * kib, blockWriteBytes: 10 * kib });
  const filter = disk.getByRole('combobox', { name: 'Disk I/O service filter' });
  await user.click(filter);
  await user.click(screen.getByRole('option', { name: 'db' }));
  expect(data()).toMatchObject({ blockReadBytes: 20 * kib, blockWriteBytes: 10 * kib });
  await user.click(disk.getByRole('radio', { name: 'Throughput' }));
  expect(data()).toMatchObject({ blockReadBytes: 2 * kib, blockWriteBytes: kib });

  await user.click(filter);
  await user.click(screen.getByRole('option', { name: 'cache' }));
  expect(disk.getByText('Disk I/O is not reported in the selected period.')).toBeVisible();
});

it('preserves saved totals when live replicas report partially or a closed bucket is replayed', () => {
  const history = [{ serviceName: 'web', containerIds: ['a', 'b'], stats: [sample(101, 80), sample(111, 100)] }];
  const series = buildServiceSeries(
    history,
    [container('a'), container('b')],
    {
      a: [sample(101, 10), sample(111, 20), sample(121, 30)],
      b: [sample(101, 10), sample(121, 40)],
    },
    10,
  );
  expect(series[0].stats.map((s) => [s.created, s.cpuUsage])).toEqual([
    [100, 80],
    [110, 100],
    [120, 70],
  ]);
  const stopped = { ...container('b'), state: ContainerStateStatus.Exited };
  expect(
    buildServiceSeries(history, [container('a'), stopped], { a: [sample(121, 30)] }, 10)[0].stats.at(-1)?.cpuUsage,
  ).toBe(30);
});

it('can select a service named all without selecting every service', async () => {
  const now = Math.floor(Date.now() / 1000);
  vi.mocked(useRead).mockReturnValue({
    data: {
      data: {
        services: [
          { serviceName: 'all', containerIds: [], stats: [sample(now - 60, 10)] },
          { serviceName: 'web', containerIds: [], stats: [sample(now - 60, 20)] },
        ],
      },
    },
    isLoading: false,
    refetch: vi.fn(),
  } as unknown as ReturnType<typeof useRead>);
  render(<StackStats stackId="stack" containers={[]} />);
  const user = userEvent.setup();
  const filter = screen.getByRole('combobox', { name: 'CPU Usage service filter' });
  await user.click(filter);
  await user.click(screen.getByRole('option', { name: 'all' }));
  expect(filter).toHaveTextContent('all');
  const cpu = JSON.parse(
    within(filter.closest<HTMLElement>('[data-slot="card"]')!).getByTestId('chart').getAttribute('data-samples')!,
  );
  expect(cpu.at(-1).cpuUsage).toBe(10);
});

it('waits for an older history request before refreshing changed membership', () => {
  const refetch = vi.fn();
  const result = { data: { data: { services: [] } }, isLoading: true, isFetching: true, refetch };
  vi.mocked(useRead).mockReturnValue(result as unknown as ReturnType<typeof useRead>);
  const { rerender } = render(<StackStats stackId="stack" containers={[]} />);
  rerender(<StackStats stackId="stack" containers={[container('replacement')]} />);
  expect(refetch).not.toHaveBeenCalled();
  vi.mocked(useRead).mockReturnValue({ ...result, isLoading: false, isFetching: false } as unknown as ReturnType<
    typeof useRead
  >);
  rerender(<StackStats stackId="stack" containers={[container('replacement')]} />);
  expect(refetch).toHaveBeenCalledTimes(1);
});

it('keeps current stack usage separate from the chart averages', () => {
  const now = Math.floor(Date.now() / 1000);
  vi.mocked(useRead).mockReturnValue({
    data: { data: { services: [{ serviceName: 'web', containerIds: ['a'], stats: [sample(now - 60, 1)] }] } },
    isLoading: false,
    refetch: vi.fn(),
  } as unknown as ReturnType<typeof useRead>);
  render(<StackStats stackId="stack" containers={[{ ...container('a'), containerStat: sample(now, 42) }]} />);
  expect(screen.getByText('Current').nextElementSibling).toHaveTextContent('42.00%');
  expect(screen.getAllByText('Average')[0].nextElementSibling).toHaveTextContent('21.50%');
});

it('sums replica limits within a service and displays the largest service limit for the stack', async () => {
  const now = Math.floor(Date.now() / 1000) - 5;
  const services = [
    { serviceName: 'web', containerIds: ['a', 'b'], stats: [] },
    { serviceName: 'db', containerIds: ['c'], stats: [] },
  ];
  vi.mocked(useRead).mockReturnValue({
    data: { data: { services } },
    isLoading: false,
    refetch: vi.fn(),
  } as unknown as ReturnType<typeof useRead>);
  const containers = ['a', 'b', 'c'].map((id) => ({ ...container(id), containerStat: sample(now, 1) }));
  render(<StackStats stackId="stack" containers={containers} />);
  expect(screen.getByText('Largest service limit').nextElementSibling).toHaveTextContent('400 B');
  const user = userEvent.setup();
  await user.click(screen.getByRole('combobox', { name: 'Memory Usage service filter' }));
  await user.click(screen.getByRole('option', { name: 'db' }));
  expect(screen.getByText('Limit').nextElementSibling).toHaveTextContent('200 B');
});

it('preserves unknown active cache when combining live replicas', () => {
  const history = [{ serviceName: 'web', containerIds: ['a', 'b'], stats: [] }];
  const known = { ...sample(301, 1), memoryActiveCache: 20 };
  const unknown = { ...sample(301, 1), memoryActiveCache: null };
  const combined = buildServiceSeries(history, [container('a'), container('b')], { a: [known], b: [unknown] }, 60);
  expect(combined[0].stats[0].memoryActiveCache).toBeNull();
  expect(combined[0].stats[0].memoryActive).toBe(200);
});

it('keeps per-chart service selection and period totals through pause, zoom and expansion', async () => {
  const now = Math.floor(Date.now() / 1000) - 5;
  const service = (name: string, rate: number) => ({
    serviceName: name,
    containerIds: [name],
    stats: [now - 60, now - 30].map((time) => ({
      ...sample(time, 5),
      rxBytes: 10000000,
      rxBytesDelta: rate * 10,
      rxBytesPerSecond: rate,
    })),
  });
  const result = (rate: number) =>
    ({
      data: { data: { services: [service('db', 1024), service('web', rate)] } },
      isLoading: false,
      refetch: vi.fn(),
    }) as unknown as ReturnType<typeof useRead>;
  vi.mocked(useRead).mockReturnValue(result(2048));
  const { rerender } = render(<StackStats stackId="stack" containers={[]} />);
  const user = userEvent.setup();
  expect(screen.getByText('60 kB total')).toBeVisible();
  await user.click(screen.getByRole('combobox', { name: 'Network Usage service filter' }));
  await user.click(screen.getByRole('option', { name: 'web' }));
  expect(screen.getByText('40 kB total')).toBeVisible();
  expect(screen.getByRole('combobox', { name: 'CPU Usage service filter' })).toHaveTextContent('All services');
  await user.click(screen.getByRole('button', { name: 'Pause charts' }));
  await user.click(screen.getByRole('button', { name: 'Zoom to data' }));
  await user.click(screen.getByRole('button', { name: 'Expand Network Usage' }));
  vi.mocked(useRead).mockReturnValue(result(3072));
  rerender(<StackStats stackId="stack" containers={[]} />);
  expect(screen.queryByText('CPU Usage')).not.toBeInTheDocument();
  expect(screen.getByText('40 kB total')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Resume charts' }));
  expect(screen.getByText('60 kB total')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Collapse Network Usage' }));
  expect(screen.getByRole('combobox', { name: 'Network Usage service filter' })).toHaveTextContent('web');
});
