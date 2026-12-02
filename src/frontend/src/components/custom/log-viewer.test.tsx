import { fireEvent, screen, waitFor } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import { LogViewer } from './log-viewer';

describe('LogViewer empty message', () => {
  it('shows a waiting message until streamed lines arrive', () => {
    const { rerender } = renderCitadel(<LogViewer logs={[]} emptyMessage="Waiting for logs…" />);

    expect(screen.getByText('Waiting for logs…')).toBeVisible();
    expect(screen.queryByText('No logs available...')).not.toBeInTheDocument();

    rerender(<LogViewer logs={[{ message: 'Container started' }]} emptyMessage="Waiting for logs…" />);

    expect(screen.getByText('Container started')).toBeVisible();
    expect(screen.queryByText('Waiting for logs…')).not.toBeInTheDocument();
  });

  it('retains the default message for other log viewers', () => {
    renderCitadel(<LogViewer logs={[]} />);
    expect(screen.getByText('No logs available...')).toBeVisible();
  });
});

describe('LogViewer search', () => {
  const logs = [
    { message: 'Server initialized' },
    { message: '\x1b[31mWARN\x1b[0mING no password' },
    { message: 'Ready & listening' },
    { message: 'warning: low memory' },
  ];
  const marks = () => [...document.querySelectorAll('mark')].map((mark) => mark.textContent);
  const activeRow = () =>
    document.querySelector('[aria-current="true"]')?.closest('[data-index]')?.getAttribute('data-index');
  const open = async () => {
    const view = renderCitadel(<LogViewer logs={logs} />);
    await view.user.click(screen.getByRole('button', { name: 'Search logs' }));
    return { ...view, input: screen.getByRole('textbox', { name: 'Search logs' }) };
  };

  it('highlights matches across color codes and keeps every line', async () => {
    const { user, input } = await open();
    expect(input).toHaveFocus();
    await user.type(input, 'warning');

    expect(screen.getByText('1 of 2')).toBeVisible();
    expect(marks()).toEqual(['WARNING', 'warning']);
    expect(screen.getByText('WARN').style.color).toBeTruthy();
    expect(screen.getByText('Server initialized')).toBeVisible();
  });

  it('moves between matches with Enter and the arrows, and wraps around', async () => {
    const { user, input } = await open();
    await user.type(input, 'warning');
    expect(activeRow()).toBe('1');

    await user.keyboard('{Enter}');
    expect(screen.getByText('2 of 2')).toBeVisible();
    expect(activeRow()).toBe('3');

    await user.click(screen.getByRole('button', { name: 'Next match' }));
    expect(activeRow()).toBe('1');
    await user.click(screen.getByRole('button', { name: 'Previous match' }));
    expect(activeRow()).toBe('3');
    await user.type(input, '{Shift>}{Enter}{/Shift}');
    expect(activeRow()).toBe('1');
  });

  it('matches escaped characters and says when nothing matches', async () => {
    const { user, input } = await open();
    await user.type(input, 'ready &');
    expect(marks()).toEqual(['Ready &']);

    await user.type(input, '&&');
    expect(screen.getByText('No matches')).toBeVisible();
    expect(screen.getByText('Server initialized')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Next match' })).not.toBeInTheDocument();
  });

  it.each([
    ['Escape', (user: ReturnType<typeof renderCitadel>['user']) => user.keyboard('{Escape}')],
    [
      'the close button',
      (user: ReturnType<typeof renderCitadel>['user']) =>
        user.click(screen.getByRole('button', { name: 'Close search' })),
    ],
  ])('clears the highlights and returns focus with %s', async (_, close) => {
    const { user, input } = await open();
    await user.type(input, 'warning');
    await close(user);

    expect(marks()).toEqual([]);
    expect(screen.getByRole('button', { name: 'Search logs' })).toHaveFocus();
    expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Close search' })).not.toBeInTheDocument();
  });

  it('closes with Escape after using the arrows', async () => {
    const { user, input } = await open();
    await user.type(input, 'warning');
    await user.click(screen.getByRole('button', { name: 'Next match' }));
    await user.keyboard('{Escape}');

    expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
  });

  it('keeps the current match while the query gets longer', async () => {
    const { user, input } = await open();
    await user.type(input, 'warn{Enter}');
    expect(activeRow()).toBe('3');
    await user.type(input, 'ing');

    expect(activeRow()).toBe('3');
    await user.type(input, ' no');
    expect(activeRow()).toBe('1');
  });
});

describe('LogViewer scrolling', () => {
  const lines = (count: number) => Array.from({ length: count }, (_, index) => ({ message: `line ${index}` }));
  const scroller = () => document.querySelector<HTMLElement>('[data-index]')!.parentElement!.parentElement!;
  const contentHeight = () => {
    const spacers = [...scroller().querySelectorAll<HTMLElement>('[aria-hidden][style*="height"]')];
    const rows = [...scroller().querySelectorAll<HTMLElement>('[data-index]')];
    return [...spacers.map((spacer) => parseFloat(spacer.style.height)), ...rows.map((row) => row.offsetHeight)].reduce(
      (sum, height) => sum + height,
    );
  };
  const scrollTo = (top: number) => {
    scroller().scrollTop = top;
    fireEvent.scroll(scroller());
  };

  beforeEach(() => localStorage.clear());
  afterEach(() => vi.restoreAllMocks());

  it('forgets wrapped heights when wrapping is turned off', async () => {
    vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
      return this.className.includes('whitespace-pre-wrap') ? 60 : 20;
    });
    vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(20_000);
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(600);
    const { user } = renderCitadel(<LogViewer logs={lines(200)} autoScroll={false} wrapLines={false} allowWrap />);
    scroller().scrollTo = function (this: HTMLElement, options?: ScrollToOptions | number) {
      if (typeof options !== 'object' || options.top === undefined) return;
      this.scrollTop = options.top;
      fireEvent.scroll(this);
    } as typeof HTMLElement.prototype.scrollTo;
    const wrap = screen.getByRole('button', { name: 'Wrap Lines' });
    const before = contentHeight();

    await user.click(wrap);
    await user.click(screen.getByRole('button', { name: 'Search logs' }));
    await user.keyboard('line 150');
    await waitFor(() => expect(screen.getByText('line 150')).toBeVisible());
    await user.keyboard('{Escape}');
    expect(contentHeight()).toBeGreaterThan(before + 2000);

    await user.click(wrap);
    expect(contentHeight()).toBeCloseTo(before, -2);
  });

  it('keeps previously measured wrapped rows when a batch arrives while reading older output', () => {
    vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockReturnValue(60);
    vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(20_000);
    const { rerender } = renderCitadel(<LogViewer logs={lines(240)} wrapLines />);
    scrollTo(3400);
    const before = contentHeight();
    const first = scroller().querySelector('[data-index]')!.getAttribute('data-index');
    expect(Number(first)).toBeGreaterThan(0);

    rerender(<LogViewer logs={lines(245)} wrapLines />);
    expect(scroller().scrollTop).toBe(3400);
    expect(scroller().querySelector('[data-index]')).toHaveAttribute('data-index', first);
    // The five unseen rows add their estimated height. Earlier, offscreen rows retain their measured height.
    expect(contentHeight() - before).toBeCloseTo(5 * 19.2);
  });

  it('follows new lines until the user scrolls up', () => {
    vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(5000);
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(600);
    const { rerender } = renderCitadel(<LogViewer logs={lines(100)} />);
    expect(scroller().scrollTop).toBe(5000);

    scrollTo(1000);
    rerender(<LogViewer logs={lines(120)} />);
    expect(scroller().scrollTop).toBe(1000);

    scrollTo(4400);
    rerender(<LogViewer logs={lines(140)} />);
    expect(scroller().scrollTop).toBe(5000);
  });
});
