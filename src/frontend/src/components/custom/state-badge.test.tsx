import { render, screen } from '@testing-library/react';
import { StateBadge } from './state-badge';

describe('StateBadge', () => {
  it.each([
    ['Healthy', 'text-status-success-foreground'],
    ['Starting', 'text-status-queued-foreground'],
    ['Unhealthy', 'text-status-danger-foreground'],
    ['NoCheck', 'text-status-neutral-foreground'],
    ['Disabled', 'text-status-neutral-foreground'],
    ['NotRunning', 'text-status-neutral-foreground'],
    ['Unknown', 'text-status-unknown-foreground'],
  ])('uses health semantics for %s', (value, color) => {
    render(<StateBadge kind="health" value={value} label={value} />);
    const label = screen.getByText(value);
    expect(label).toHaveClass('text-foreground');
    expect(label.closest('[data-slot="badge"]')).toHaveClass(color);
  });
  it('uses resource-specific state semantics', () => {
    const { rerender } = render(<StateBadge value="Running" kind="swarmTask" />);
    expect(screen.getByText('Running')).toHaveClass('text-status-success-foreground');

    rerender(<StateBadge value="Running" kind="run" />);
    expect(screen.getByText('Running')).toHaveClass('text-status-info-foreground');
  });

  it('allows a display label without changing state mapping', () => {
    render(<StateBadge value="ApplyingRetention" kind="run" label="Applying retention" />);
    expect(screen.getByText('Applying retention')).toHaveClass('text-status-info-foreground');
  });

  it.each([
    ['Private', 'Private', 'text-status-neutral-foreground'],
    ['Restricted', 'Restricted', 'text-status-special-foreground'],
    ['InstanceShared', 'Everyone in this instance', 'text-status-info-foreground'],
  ])('uses a distinct visibility color for %s', (value, label, color) => {
    render(<StateBadge kind="visibility" value={value} label={label} />);
    expect(screen.getByText(label)).toHaveClass(color);
  });

  it('supports boolean resource states without treating false as missing', () => {
    render(<StateBadge value={false} />);
    expect(screen.getByText('false')).toHaveClass('text-status-neutral-foreground');
  });

  it('shows a paused state as a warning', () => {
    render(<StateBadge value="Paused" />);
    expect(screen.getByText('Paused')).toHaveClass('text-status-warning-foreground');
  });

  it.each([
    ['activity', 'Information', 'Info', 'text-status-info-foreground'],
    ['activity', 'Failure', 'Failure', 'text-status-danger-foreground'],
    ['alertSeverity', 'Critical', 'Critical', 'text-status-danger-foreground'],
    ['alertEvent', 'Acknowledged', 'Acknowledged', 'text-status-warning-foreground'],
    ['alertEvent', 'Resolved', 'Resolved', 'text-status-success-foreground'],
  ] as const)('maps %s value %s to its existing label and color', (kind, value, label, className) => {
    render(<StateBadge value={value} kind={kind} />);
    expect(screen.getByText(label)).toHaveClass(className);
  });
  it('distinguishes a running container from an executing job', () => {
    const { rerender } = render(<StateBadge value="Running" kind="container" />);
    expect(screen.getByText('Running')).toHaveClass('text-status-success-foreground');
    rerender(<StateBadge value="Running" kind="run" />);
    expect(screen.getByText('Running')).toHaveClass('text-status-info-foreground');
  });

  it('shows processing while a resource command is in progress', () => {
    const { rerender } = render(<StateBadge value="Healthy" isProcessing />);
    expect(screen.getByText('Processing')).toBeVisible();
    expect(screen.queryByText('Healthy')).not.toBeInTheDocument();
    rerender(<StateBadge value="Healthy" />);
    expect(screen.getByText('Healthy')).toBeVisible();
  });

  it('preserves unknown activity states instead of labelling them failures', () => {
    render(<StateBadge value={null} kind="activity" />);
    expect(screen.getByText('Unknown')).toHaveClass('text-status-unknown-foreground');
  });
});
