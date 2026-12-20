import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { cloneElement, type ReactElement } from 'react';
import { ContainerStateStatus, type ContainerStatView } from '@/api/generated/api.types';
import { useStatsRange } from '@/hooks/useStatsRange';
import { ContainerStatsCharts } from '../container-stats';

vi.mock('recharts', async (importOriginal) => ({
  ...(await importOriginal<typeof import('recharts')>()),
  ResponsiveContainer: ({ children }: { children: ReactElement<{ width: number; height: number }> }) =>
    cloneElement(children, { width: 500, height: 208 }),
}));

const now = Math.floor(Date.now() / 1000) - 5;
const sample = (created: number, cpuUsage: number) =>
  ({
    created,
    cpuUsage,
    memoryActive: 2048,
    memoryLimit: 8192,
    memoryCache: 0,
    rxBytesDelta: 1024,
    txBytesDelta: 0,
    rxBytesPerSecond: 128,
    txBytesPerSecond: 0,
    blockReadBytesDelta: 256,
    blockWriteBytesDelta: 0,
    blockReadBytesPerSecond: 32,
    blockWriteBytesPerSecond: 0,
  }) as ContainerStatView;

function Panels({ cpu = 0, at = now }: { cpu?: number; at?: number }) {
  const range = useStatsRange();
  const baseStats = [sample(at - 30, 8), sample(at, cpu)];
  return (
    <ContainerStatsCharts
      resource={{ state: ContainerStateStatus.Running, containerStat: baseStats[1] }}
      query={{ range, isLoading: false, baseStats }}
      liveStats={[]}
    />
  );
}
beforeEach(() => localStorage.clear());

it('shows real zero, plotted averages, peaks, and independent I/O preferences', () => {
  localStorage.setItem('stats-disk-view', '"accumulated"');
  render(<Panels />);
  expect(screen.queryByText('Live')).not.toBeInTheDocument();
  expect(screen.getByText('0.00%')).toBeVisible();
  expect(screen.getByText('4.00%')).toBeVisible();
  expect(screen.getByText('8.00%')).toBeVisible();
  const network = within(screen.getByRole('radiogroup', { name: 'Network Usage view' }));
  expect(network.getByRole('radio', { name: 'Throughput' })).toBeChecked();
  expect(screen.getByText('128 B/s')).toBeVisible();
  expect(screen.getByText('2 kB total')).toBeVisible();
  const disk = within(screen.getByRole('radiogroup', { name: 'Disk I/O view' }));
  expect(disk.getByRole('radio', { name: 'Accumulated' })).toBeChecked();
  fireEvent.click(network.getByRole('radio', { name: 'Accumulated' }));
  expect(screen.getByText('Received').nextElementSibling).toHaveTextContent(/^2 kB$/);
});

it('freezes the displayed snapshot and resumes at the newest reading', () => {
  const { rerender } = render(<Panels />);
  fireEvent.click(screen.getByRole('button', { name: 'Pause charts' }));
  rerender(<Panels cpu={12} />);
  expect(screen.getByText('Paused')).toBeVisible();
  expect(screen.getByText('0.00%')).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Resume charts' }));
  expect(screen.queryByText('Paused')).not.toBeInTheDocument();
  expect(screen.getByText('Current').nextElementSibling).toHaveTextContent('12.00%');
  rerender(<Panels at={now - 100} />);
  expect(screen.getByText('No live data')).toBeVisible();
  expect(screen.queryByText('Current')).not.toBeInTheDocument();
  rerender(<Panels />);
  expect(screen.queryByText('No live data')).not.toBeInTheDocument();
  expect(screen.queryByText('Live')).not.toBeInTheDocument();
});

it('keeps range totals when zooming or focusing on a chart', () => {
  render(<Panels />);
  expect(screen.queryByText(/First sample/)).not.toBeInTheDocument();
  expect(screen.queryByText('Zoom to data')).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Zoom to data' }));
  expect(screen.getByText('2 kB total')).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Expand Network Usage' }));
  expect(screen.queryByText('CPU Usage')).not.toBeInTheDocument();
  expect(screen.getByText('2 kB total')).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Collapse Network Usage' }));
  expect(screen.getByText('CPU Usage')).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Show full range' }));
  expect(screen.getByRole('button', { name: 'Zoom to data' })).toBeVisible();
});

it('switches between seven days, yesterday and a live quick range without a calendar', async () => {
  const user = userEvent.setup();
  render(<Panels />);
  expect(screen.queryByRole('button', { name: 'Custom range' })).not.toBeInTheDocument();
  const picker = screen.getByRole('combobox', { name: 'Time range' });
  await user.click(screen.getByRole('radio', { name: '7d' }));
  expect(picker).toHaveTextContent('7 days');
  await user.click(picker);
  await user.click(screen.getByRole('option', { name: 'Yesterday' }));
  expect(picker).toHaveTextContent('Yesterday');
  expect(screen.queryByRole('button', { name: 'Pause charts' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('radio', { name: '15m' }));
  expect(screen.getByRole('button', { name: 'Pause charts' })).toBeEnabled();
});
