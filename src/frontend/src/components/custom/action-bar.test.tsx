import userEvent from '@testing-library/user-event';
import * as viewport from '@/hooks/use-mobile';
import { act, render, screen } from '@testing-library/react';
import { ActionButton } from './action-with-dialog';
import { LayoutContext } from '@/lib/context/layout-context';
import { GenericActionBar, GenericActionBarButtons } from './action-bar';

const layoutContext = {
  theme: { mode: 'light' as const },
  sidebarMinimized: false,
  mobileMenuVisible: false,
  toggleSidebar: vi.fn(),
  setSidebarOpen: vi.fn(),
  toggleMobileMenu: vi.fn(),
  toggleThemeColor: vi.fn(),
  setThemeMode: vi.fn(),
};

describe('GenericActionBarButtons', () => {
  it('uses the responsive grid for grouped actions without standalone actions', () => {
    const StartAction = () => <button type="button">Start</button>;
    const StopAction = () => <button type="button">Stop</button>;

    render(<GenericActionBarButtons resource={{}} actions={[StartAction, StopAction]} />);

    const toolbar = screen.getByRole('button', { name: 'Start' }).closest('[role="group"]')?.parentElement;
    const groupedActions = screen.getByRole('group');

    expect(toolbar).toHaveClass('grid', 'w-full', 'grid-cols-2');
    expect(groupedActions).toHaveClass('grid', 'w-full', 'grid-cols-2');
  });

  it('renders standalone actions outside the grouped actions', () => {
    const ApplyAction = () => <button type="button">Apply</button>;
    const CheckUpdatesAction = () => <button type="button">Check for updates</button>;

    render(<GenericActionBarButtons resource={{}} actions={[ApplyAction]} standaloneActions={[CheckUpdatesAction]} />);

    const apply = screen.getByRole('button', { name: 'Apply' });
    const checkUpdates = screen.getByRole('button', { name: 'Check for updates' });
    const toolbar = checkUpdates.parentElement?.parentElement;
    const groupedActions = apply.closest('[role="group"]');

    expect(toolbar).toHaveClass('grid', 'w-full', 'grid-cols-2');
    expect(groupedActions).toHaveClass('grid', 'w-full', 'grid-cols-2');
    expect(checkUpdates.closest('[role="group"]')).toBeNull();
    expect(checkUpdates.compareDocumentPosition(apply) & Node.DOCUMENT_POSITION_FOLLOWING).not.toBe(0);
  });
});

describe('GenericActionBar', () => {
  it('renders standalone selection actions outside the grouped actions', () => {
    const StartAction = () => <button type="button">Start</button>;
    const AdoptAction = () => <button type="button">Adopt Container</button>;

    render(
      <LayoutContext.Provider value={layoutContext}>
        <GenericActionBar
          selectedItems={[{ id: '1' }]}
          allItems={[{ id: '1' }]}
          resource="Container"
          actions={[StartAction]}
          standaloneActions={[AdoptAction]}
        />
      </LayoutContext.Provider>,
    );

    expect(screen.getByRole('button', { name: 'Adopt Container' }).closest('[role="group"]')).toBeNull();
    expect(screen.getByRole('button', { name: 'Start' }).closest('[role="group"]')).not.toBeNull();
  });

  it('uses a resource-aware selected count when provided', () => {
    const Action = () => <button type="button">Action</button>;

    render(
      <LayoutContext.Provider value={layoutContext}>
        <GenericActionBar
          selectedItems={[{ id: 'stack' }]}
          selectedCount={2}
          allItems={[{ id: 'one' }, { id: 'two' }]}
          resource="Container"
          actions={[Action]}
        />
      </LayoutContext.Provider>,
    );

    expect(screen.getByText('2 of 2 containers selected.')).toBeVisible();
  });

  it('names multi-word resources in the selection count', () => {
    render(
      <LayoutContext.Provider value={layoutContext}>
        <GenericActionBar
          selectedItems={[{ id: 'one' }]}
          allItems={[{ id: 'one' }, { id: 'two' }]}
          resource="GitRepository"
          actions={[]}
        />
      </LayoutContext.Provider>,
    );

    expect(screen.getByText('1 of 2 git repositories selected.')).toBeVisible();
  });

  it('supports scoped selection labels', () => {
    const RevokeAction = () => <button type="button">Revoke</button>;

    render(
      <LayoutContext.Provider value={layoutContext}>
        <GenericActionBar
          selectedItems={[{ id: 'token-1' }]}
          allItems={[{ id: 'token-1' }, { id: 'token-2' }]}
          resource="ServiceAccount"
          resourceLabel="token"
          actions={[RevokeAction]}
        />
      </LayoutContext.Provider>,
    );

    expect(screen.getByText('1 of 2 tokens selected.')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Revoke' }).closest('[role="group"]')).not.toBeNull();
  });

  it.each([
    [false, 'lg:left-[var(--sidebar-width)]'],
    [true, 'lg:left-[var(--sidebar-width-icon)]'],
  ])('uses the available content width when sidebar minimized is %s', (sidebarMinimized, expectedLeftClass) => {
    const DeleteAction = () => <button type="button">Delete</button>;

    render(
      <LayoutContext.Provider value={{ ...layoutContext, sidebarMinimized }}>
        <GenericActionBar
          selectedItems={[{ id: '1' }]}
          allItems={[{ id: '1' }, { id: '2' }]}
          resource="Container"
          actions={[DeleteAction]}
        />
      </LayoutContext.Provider>,
    );

    const actionBar = screen.getByRole('status').closest('[data-slot="action-bar"]');
    expect(actionBar).toHaveClass('fixed', 'inset-x-0', expectedLeftClass, 'justify-center', 'md:bottom-6');
    expect(actionBar).not.toHaveAttribute('style');
    expect(screen.getByText('1 selected')).toBeVisible();
    expect(screen.getByRole('status')).toHaveTextContent('1 of 2 containers selected.');
    expect(screen.getByRole('button', { name: 'Clear selection' })).toHaveAttribute('aria-keyshortcuts', 'Escape');
  });

  it('keeps toasts beside the bar only while there is room on the right', () => {
    let resize: () => void;
    const Observer = window.ResizeObserver;
    vi.spyOn(window, 'ResizeObserver').mockImplementation(
      class extends Observer {
        constructor(callback: ResizeObserverCallback) {
          super(callback);
          resize = () => callback([], this);
        }
      },
    );
    const rows = [{ id: 'one' }];
    render(
      <LayoutContext.Provider value={layoutContext}>
        <GenericActionBar selectedItems={rows} allItems={rows} resource="Container" actions={[]} />
      </LayoutContext.Provider>,
    );
    const bar = screen.getByRole('status').closest('.selection-toolbar')!;
    let width = 1450;
    Object.defineProperty(bar.parentElement, 'clientWidth', { get: () => width });
    Object.defineProperty(bar, 'offsetWidth', { value: 510 });
    resize!();
    expect(bar).toHaveAttribute('data-toast-fits');
    width = 1180;
    resize!();
    expect(bar).not.toHaveAttribute('data-toast-fits');
  });

  it('makes the exiting bar inert and cancels its removal on a new selection', () => {
    const rows = [{ id: 'one' }, { id: 'two' }];
    const view = (selected: typeof rows) => (
      <LayoutContext.Provider value={layoutContext}>
        <GenericActionBar selectedItems={selected} allItems={rows} resource="Container" actions={[]} />
      </LayoutContext.Provider>
    );
    const { rerender } = render(view(rows));
    const bar = screen.getByRole('status').closest('.selection-toolbar')!;
    const exit = Object.assign(new EventTarget(), { animationName: 'selection-slide-out' });
    Object.defineProperty(bar, 'getAnimations', { value: () => [exit] });

    rerender(view([]));
    expect(bar.parentElement).toHaveAttribute('inert');
    expect(bar.parentElement).toHaveAttribute('aria-hidden', 'true');
    rerender(view(rows.slice(1)));
    act(() => {
      exit.dispatchEvent(new Event('cancel'));
    });
    expect(bar.parentElement).not.toHaveAttribute('inert');
    expect(screen.getByRole('status')).toHaveTextContent('1 of 2 containers selected.');

    rerender(view([]));
    act(() => {
      exit.dispatchEvent(new Event('finish'));
    });
    expect(bar).not.toBeInTheDocument();
  });

  it('keeps the overflow tooltip out of the pointer path to the next action', async () => {
    const user = userEvent.setup();
    const rows = [{ id: 'one' }];
    const details = vi.fn();
    render(
      <LayoutContext.Provider value={layoutContext}>
        <GenericActionBar
          selectedItems={rows}
          allItems={rows}
          resource="Container"
          actions={[
            () => <button>Start</button>,
            () => <button>Stop</button>,
            () => <button>Pause</button>,
            () => <ActionButton title="Restart" icon={null} disabled disabledReason="Container stopped" />,
            () => <button onClick={details}>Details</button>,
          ]}
        />
      </LayoutContext.Provider>,
    );
    await user.click(screen.getByRole('button', { name: 'More' }));
    await user.hover(screen.getByRole('button', { name: 'Restart' }).parentElement!);
    const tooltip = await screen.findByRole('tooltip');
    expect(tooltip).toHaveTextContent('Container stopped');
    expect(tooltip.closest('[data-slot="tooltip-content"]')).toHaveClass('pointer-events-none');
    await user.click(screen.getByRole('button', { name: 'Details' }));
    expect(details).toHaveBeenCalledOnce();
  });

  it('explains unavailable actions on tap without invoking them on small screens', async () => {
    const media = window.matchMedia('(max-width: 767px)');
    vi.mocked(window.matchMedia).mockReturnValue({ ...media, matches: true });
    const user = userEvent.setup();
    const rows = [{ id: 'one' }];
    const restart = vi.fn();
    render(
      <LayoutContext.Provider value={layoutContext}>
        <GenericActionBar
          selectedItems={rows}
          allItems={rows}
          resource="Container"
          actions={[
            () => (
              <ActionButton title="Restart" icon={null} disabled disabledReason="Container stopped" onClick={restart} />
            ),
          ]}
        />
      </LayoutContext.Provider>,
    );
    await user.click(screen.getByRole('button', { name: 'Actions' }));
    const info = screen.getByLabelText('Why is Restart unavailable?');
    await user.click(info);
    expect(screen.getByText('Container stopped')).toBeVisible();
    await user.click(info);
    expect(screen.getByText('Container stopped')).not.toBeVisible();
    expect(restart).not.toHaveBeenCalled();
  });

  it('closes the selection menu on layout changes without clearing the selection', async () => {
    const mobile = vi.spyOn(viewport, 'useIsMobile').mockReturnValue(true);
    const rows = [{ id: 'one' }];
    const toolbar = () => (
      <LayoutContext.Provider value={layoutContext}>
        <GenericActionBar
          selectedItems={rows}
          allItems={rows}
          resource="Container"
          actions={[() => <button>Start</button>]}
        />
      </LayoutContext.Provider>
    );
    const { rerender } = render(toolbar());
    await userEvent.click(screen.getByRole('button', { name: 'Actions' }));
    expect(screen.getByRole('button', { name: 'Start' })).toBeVisible();
    mobile.mockReturnValue(false);
    rerender(toolbar());
    expect(screen.getByRole('button', { name: 'Start' })).toBeVisible();
    mobile.mockReturnValue(true);
    rerender(toolbar());
    expect(screen.getByRole('button', { name: 'Actions' })).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByRole('button', { name: 'Start' })).toBeNull();
  });

  it('keeps common actions inline and exposes the remaining actions in keyboard order', async () => {
    const user = userEvent.setup();
    const rows = [{ id: 'one' }, { id: 'two' }];
    const run = vi.fn();
    render(
      <LayoutContext.Provider value={layoutContext}>
        <GenericActionBar
          selectedItems={rows}
          allItems={rows}
          resource="Container"
          actions={[
            () => <button>Start</button>,
            () => <button>Stop</button>,
            () => <button>Pause</button>,
            ({ resources }) => <button onClick={() => run(resources)}>Restart</button>,
          ]}
        />
      </LayoutContext.Provider>,
    );

    const more = screen.getByRole('button', { name: 'More' });
    expect(screen.queryByRole('button', { name: 'Restart' })).not.toBeInTheDocument();
    screen.getByRole('button', { name: 'Pause' }).focus();
    await user.tab();
    expect(more).toHaveFocus();
    await user.keyboard('{Enter}');
    expect(more).toHaveAttribute('aria-expanded', 'true');
    await user.tab();
    expect(screen.getByRole('button', { name: 'Restart' })).toHaveFocus();
    await user.keyboard('{Enter}');
    expect(run).toHaveBeenCalledExactlyOnceWith(rows);
    await user.keyboard('{Escape}');
    expect(more).toHaveFocus();
    expect(more).toHaveAttribute('aria-expanded', 'false');
    await user.click(more);
    await user.click(document.body);
    expect(more).toHaveAttribute('aria-expanded', 'false');
  });
});
