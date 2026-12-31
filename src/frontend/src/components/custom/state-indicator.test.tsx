import { PlatformStatus } from '@/api/generated/api.types';
import { render, screen } from '@testing-library/react';
import { getStateIconAppearance, StateIndicator } from './state-indicator';

it('keeps the default table indicator as a dot', () => {
  const { container } = render(<StateIndicator value="Healthy" />);
  expect(container.querySelector('[data-slot="badge"]')).not.toBeInTheDocument();
  expect(container.querySelector('.rounded-full')).toBeInTheDocument();
});

it('uses readable labels for enabled and usage badges', () => {
  const { rerender } = render(<StateIndicator variant="badge" value={true} enableLabel />);
  expect(screen.getByText('Enabled')).toHaveAttribute('data-slot', 'badge');
  rerender(<StateIndicator variant="badge" value={false} enableLabel />);
  expect(screen.getByText('Disabled')).toBeVisible();
  rerender(<StateIndicator variant="badge" value={true} />);
  expect(screen.getByText('In use')).toBeVisible();
  rerender(<StateIndicator variant="badge" value={false} />);
  expect(screen.getByText('Unused')).toBeVisible();
});

it('keeps resource-specific badge meanings and diagnostic details', () => {
  const { rerender } = render(<StateIndicator variant="badge" value="Running" kind="buildRun" />);
  expect(screen.getByText('Running')).toHaveClass('text-status-info-foreground');
  rerender(<StateIndicator variant="badge" value="Running" kind="swarmTask" />);
  expect(screen.getByText('Running')).toHaveClass('text-status-success-foreground');
  rerender(<StateIndicator variant="badge" value="ready:drain" kind="swarmNode" />);
  expect(screen.getByText('Ready · Drained')).toHaveClass('text-status-neutral-foreground');
  rerender(
    <StateIndicator variant="badge" value="Invalid" kind="buildAgentPoolValidation" tooltip="Credentials rejected" />,
  );
  expect(screen.getByText('Invalid')).toHaveAttribute('title', 'Credentials rejected');
});

it('shows unavailable backup repositories as an error', () => {
  render(<StateIndicator variant="badge" value="Unavailable" />);
  expect(screen.getByText('Unavailable')).toHaveClass('text-status-danger-foreground');
});

it.each([
  ['Info', 'bg-status-info', 'text-status-info-foreground'],
  ['Warning', 'bg-status-warning', 'text-status-warning-foreground'],
  ['Critical', 'bg-status-danger', 'text-status-danger-foreground'],
])('keeps alert severity %s filters, badges and dots consistent', (value, dot, badge) => {
  const { container, rerender } = render(<StateIndicator kind="alertSeverity" value={value} />);
  expect(container.querySelector('.rounded-full')).toHaveClass(dot);
  expect(getStateIconAppearance(value, 'alertSeverity').className).toBe(dot.replace('bg-', 'text-'));
  rerender(<StateIndicator kind="alertSeverity" value={value} variant="badge" />);
  expect(screen.getByText(value)).toHaveClass(badge);
});

it.each([
  ['Running', 'bg-status-success'],
  ['Paused', 'bg-status-warning'],
  ['Restarting', 'bg-status-queued'],
  ['Removing', 'bg-status-queued'],
  ['Exited', 'bg-status-neutral'],
  ['Dead', 'bg-status-danger'],
  ['Offline', 'bg-status-danger'],
  ['Created', 'bg-status-idle'],
  ['Unknown', 'bg-status-unknown'],
])('uses the same container indicator for Docker and API state %s', (state, color) => {
  const { container, rerender } = render(<StateIndicator value={state} kind="container" />);
  expect(container.querySelector('.rounded-full')).toHaveClass(color);
  rerender(<StateIndicator value={state.toLowerCase()} kind="container" />);
  expect(container.querySelector('.rounded-full')).toHaveClass(color);
  rerender(<StateIndicator value={state.toLowerCase()} kind="container" variant="badge" />);
  expect(screen.getByText(state)).toBeVisible();
});

it.each([
  ['running', 'Running', 'bg-status-info', 'text-status-info-foreground'],
  ['backingOff', 'Backing off', 'bg-status-warning', 'text-status-warning-foreground'],
  ['failed', 'Failed', 'bg-status-danger', 'text-status-danger-foreground'],
  ['unavailable', 'Unavailable', 'bg-status-unknown', 'text-status-unknown-foreground'],
  ['notStarted', 'Not started', 'bg-status-idle', 'text-status-idle-foreground'],
  ['stopped', 'Stopped', 'bg-status-neutral', 'text-status-neutral-foreground'],
  ['waiting', 'Waiting', 'bg-status-neutral', 'text-status-neutral-foreground'],
  ['disabled', 'Disabled', 'bg-status-neutral', 'text-status-neutral-foreground'],
])('keeps job %s badges and dots consistent', (value, label, dot, badge) => {
  const { container, rerender } = render(<StateIndicator kind="job" value={value} />);
  expect(container.querySelector('.rounded-full')).toHaveClass(dot);
  rerender(<StateIndicator kind="job" value={value} variant="badge" />);
  expect(screen.getByText(label)).toHaveClass(badge);
});

it('gives status dots and spinners an accessible name', () => {
  const { rerender } = render(<StateIndicator value="Paused" kind="container" />);
  expect(screen.getByRole('img', { name: 'Paused' })).toBeInTheDocument();
  rerender(<StateIndicator value="Paused" kind="container" tooltip="Paused by an operator" />);
  expect(screen.getByRole('img', { name: 'Paused by an operator' })).toBeInTheDocument();
  rerender(<StateIndicator value="Paused" kind="container" isProcessing />);
  expect(screen.getByRole('img', { name: 'Processing' })).toBeInTheDocument();
  rerender(<StateIndicator value="Paused" kind="container" decorative />);
  expect(screen.queryByRole('img')).not.toBeInTheDocument();
});

it('uses the same Platform maintenance tone for table icons, card dots and badges', () => {
  const status = PlatformStatus.Maintenance;
  expect(getStateIconAppearance(status, 'platform').className).toContain('text-status-info');
  const { rerender } = render(<StateIndicator value={status} kind="platform" />);
  expect(screen.getByRole('img', { name: 'Maintenance' })).toHaveClass('bg-status-info');
  rerender(<StateIndicator variant="badge" value={status} kind="platform" />);
  expect(screen.getByText('Maintenance')).toHaveClass('text-status-info-foreground');
});
