import { render, screen } from '@testing-library/react';
import { WorkloadStatusBreakdown, getContainerStates } from './platform-workload-status';

it('shows only states with resources, each with a visible label', () => {
  render(<WorkloadStatusBreakdown states={getContainerStates({ running: 7, stopped: 9, paused: 0 })} />);
  const counts = screen.getAllByText(
    (_, element) => element?.tagName === 'SPAN' && /^\d+ \w+$/.test(element.textContent ?? ''),
  );
  expect(counts.map((count) => count.textContent)).toEqual(['7 running', '9 stopped']);
  expect(screen.queryByText('paused')).not.toBeInTheDocument();
});

it('renders nothing when every state is empty', () => {
  const { container } = render(<WorkloadStatusBreakdown states={getContainerStates({ running: 0, stopped: 0 })} />);
  expect(container).toBeEmptyDOMElement();
});
