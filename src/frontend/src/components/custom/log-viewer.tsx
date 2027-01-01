import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip';
import { useCopyToClipboard } from '@/hooks/useCopyToClipboard';
import { useLocalStorage } from '@/hooks/useLocalStorage';
import { cn } from '@/lib/utils';
import { useVirtualizer } from '@tanstack/react-virtual';
import Convert from 'ansi-to-html';
import {
  Check,
  ChevronDown,
  ChevronUp,
  CircleCheck,
  CircleX,
  Eraser,
  Funnel,
  Info,
  LucideIcon,
  Search,
  Timer,
  TriangleAlert,
  WrapText,
  X,
} from 'lucide-react';
import {
  memo,
  useCallback,
  useDeferredValue,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { getContainerSeriesColor } from './container-series-colors';

export interface LogEntry {
  timestamp?: string;
  message: string;
  severity?: LogSeverity;
}

interface RenderedLogEntry extends LogEntry {
  html: string;
  containerName?: string;
  severity?: LogSeverity;
}

export type LogSeverity = 'info' | 'success' | 'warning' | 'error';

export interface LogViewerProps {
  logs: string | string[] | LogEntry[];
  emptyMessage?: string;
  autoScroll?: boolean;
  focusFirstError?: boolean;
  /** Only provide for stable, complete output. Numbers refer to rendered lines before wrapping. */
  lineLink?: { path: string; line?: number };
  className?: string;
  showTimestamps?: boolean;
  wrapLines?: boolean;
  timeStamps?: boolean;
  allowWrap?: boolean;
  onClear?: () => void;
  enableSearch?: boolean;
  onSearchOpen?: () => void;
  renderToolbar?: (controls: React.ReactNode) => React.ReactNode;
  containerFilters?: string[];
  enableContainerFilter?: boolean;
}

interface QuickActionProps {
  label: string;
  icon: React.ReactNode;
  active?: boolean;
  disabled?: boolean;
  inline?: boolean;
  onClick: () => void;
  ref?: React.Ref<HTMLButtonElement>;
}

const QuickAction = ({ label, icon, active, disabled, inline, onClick, ref }: QuickActionProps) => (
  <TooltipProvider delayDuration={200}>
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          ref={ref}
          type="button"
          aria-label={label}
          disabled={disabled}
          size="icon-sm"
          aria-pressed={active}
          variant={inline ? 'ghost' : active ? 'secondary' : 'outline'}
          className={
            inline ? cn('text-muted-foreground', active && 'bg-muted text-primary') : 'rounded-full h-7 w-7 shadow-sm'
          }
          onClick={onClick}>
          {icon}
        </Button>
      </TooltipTrigger>
      <TooltipContent side={inline ? 'top' : 'left'}>{label}</TooltipContent>
    </Tooltip>
  </TooltipProvider>
);

const ansiConverter = new Convert({
  newline: false,
  escapeXML: true,
  stream: true,
});

const findMatches = (logs: RenderedLogEntry[], query: string) =>
  query ? logs.flatMap((log, index) => (stripAnsiCodes(log.message).toLowerCase().includes(query) ? [index] : [])) : [];

// Work on text ranges in the already escaped ANSI output. A match can span several colored runs.
function highlightLog(html: string, query: string) {
  const template = document.createElement('template');
  template.innerHTML = html;
  const nodes = document.createTreeWalker(template.content, NodeFilter.SHOW_TEXT);
  let node = nodes.nextNode();
  let start = 0;
  const ranges: Range[] = [];
  const literal = query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  for (const match of (template.content.textContent ?? '').matchAll(new RegExp(literal, 'gi'))) {
    while (node && start + node.textContent!.length <= match.index) {
      start += node.textContent!.length;
      node = nodes.nextNode();
    }
    if (!node) break;
    const range = document.createRange();
    range.setStart(node, match.index - start);
    const end = match.index + match[0].length;
    while (node && start + node.textContent!.length < end) {
      start += node.textContent!.length;
      node = nodes.nextNode();
    }
    if (!node) break;
    range.setEnd(node, end - start);
    ranges.push(range);
  }
  for (const range of ranges.reverse()) {
    const mark = document.createElement('mark');
    mark.append(range.extractContents());
    range.insertNode(mark);
  }
  return template.innerHTML;
}

function LogSearch({
  inline,
  query,
  current,
  total,
  onQueryChange,
  onStep,
  onClose,
}: {
  inline: boolean;
  query: string;
  current: number;
  total: number;
  onQueryChange: (query: string) => void;
  onStep: (direction: 1 | -1) => void;
  onClose: () => void;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => inputRef.current?.focus(), []);

  return (
    <div
      data-slot="log-search"
      onKeyDown={(event) => {
        if (event.key === 'Escape') {
          event.stopPropagation();
          onClose();
        }
      }}
      className={
        inline
          ? 'relative ml-auto w-full sm:max-w-sm'
          : 'absolute top-0 right-full z-10 mr-2 w-[min(18rem,calc(100vw-8rem))] animate-in rounded-md bg-popover shadow-md duration-200 fade-in slide-in-from-right-8 motion-reduce:animate-none'
      }>
      <Input
        ref={inputRef}
        aria-label="Search logs"
        placeholder="Search logs…"
        value={query}
        onChange={(event) => onQueryChange(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === 'Enter') {
            event.preventDefault();
            onStep(event.shiftKey ? -1 : 1);
          }
        }}
        className="h-7 pr-32 text-xs"
      />
      <div className="absolute inset-y-0 right-1 flex items-center text-muted-foreground">
        <span aria-live="polite" className="mr-1 text-xs whitespace-nowrap tabular-nums">
          {query && (total > 0 ? `${current + 1} of ${total}` : 'No matches')}
        </span>
        {total > 0 && (
          <>
            <Button type="button" variant="ghost" size="icon-xs" aria-label="Previous match" onClick={() => onStep(-1)}>
              <ChevronUp />
            </Button>
            <Button type="button" variant="ghost" size="icon-xs" aria-label="Next match" onClick={() => onStep(1)}>
              <ChevronDown />
            </Button>
          </>
        )}
        <Button type="button" variant="ghost" size="icon-xs" aria-label="Close search" onClick={onClose}>
          <X />
        </Button>
      </div>
    </div>
  );
}

function LogLineNumber({ path, number }: { path: string; number: number }) {
  const [copied, copy] = useCopyToClipboard(2000);
  const url = new URL(path, window.location.origin);
  url.searchParams.set('line', String(number));
  const label = copied === url.href ? 'Link copied' : 'Copy link to line ' + number;
  return (
    <button
      type="button"
      className="min-w-7 shrink-0 self-start text-right text-muted-foreground tabular-nums select-none hover:text-primary hover:underline"
      title={label}
      aria-label={label}
      onClick={() => copy(url.href)}>
      {copied === url.href ? <Check className="ml-auto size-4" /> : number}
    </button>
  );
}

// Memoised row so React skips it when only scroll position changes.
const LogRow = memo(
  ({
    log,
    index,
    showTimestamps,
    wrapLines,
    query,
    active,
    lineLink,
    ref,
  }: {
    log: RenderedLogEntry;
    index: number;
    showTimestamps: boolean;
    wrapLines: boolean;
    query: string;
    active: boolean;
    lineLink?: LogViewerProps['lineLink'];
    ref: React.Ref<HTMLDivElement>;
  }) => {
    const containerColor = log.containerName ? getContainerSeriesColor(log.containerName) : undefined;
    const severity = log.severity ? logSeverityConfig[log.severity] : undefined;
    const SeverityIcon = severity?.Icon;
    const html = useMemo(() => (query ? highlightLog(log.html, query) : log.html), [log.html, query]);

    return (
      <div
        ref={ref}
        data-index={index}
        className={cn(
          'flex gap-2 min-h-[1.2rem]',
          lineLink?.line === index + 1 && 'bg-primary/10 ring-1 ring-primary/30',
          wrapLines ? 'whitespace-pre-wrap wrap-anywhere' : 'whitespace-pre',
        )}>
        {lineLink && <LogLineNumber path={lineLink.path} number={index + 1} />}
        {showTimestamps && log.timestamp && (
          <span className="text-muted-foreground shrink-0 select-none tabular-nums">
            {log.timestamp.includes('T') ? log.timestamp.split('T')[1].slice(0, 8) : log.timestamp}
          </span>
        )}
        {log.containerName && (
          <span className={cn('shrink-0 select-none font-semibold', containerColor?.text)}>[{log.containerName}]</span>
        )}
        {SeverityIcon && <SeverityIcon className={cn('mt-0.5 size-3.5 shrink-0', severity.iconClassName)} />}
        <span
          aria-current={active || undefined}
          className={cn(
            severity?.textClassName,
            '[&_mark]:text-inherit',
            active ? '[&_mark]:bg-status-warning/70' : '[&_mark]:bg-status-warning/25',
          )}
          dangerouslySetInnerHTML={{ __html: html }}
        />
      </div>
    );
  },
);
LogRow.displayName = 'LogRow';

const logSeverityConfig = {
  info: {
    Icon: Info,
    iconClassName: 'text-status-info',
    textClassName: 'text-status-info-foreground',
  },
  success: {
    Icon: CircleCheck,
    iconClassName: 'text-status-success',
    textClassName: 'text-status-success-foreground',
  },
  warning: {
    Icon: TriangleAlert,
    iconClassName: 'text-status-warning',
    textClassName: 'text-status-warning-foreground',
  },
  error: {
    Icon: CircleX,
    iconClassName: 'text-destructive',
    textClassName: 'text-destructive',
  },
} satisfies Record<LogSeverity, { Icon: LucideIcon; iconClassName: string; textClassName: string }>;

const parseLogContainerLabel = (message: string): { containerName?: string; message: string } => {
  const match = message.match(/^\[([^\]]+)\]\s?(.*)$/s);
  if (!match) return { message };

  return {
    containerName: match[1],
    message: match[2] ?? '',
  };
};

function LogContainerFilter({
  containers,
  selectedContainers,
  onToggle,
}: {
  containers: string[];
  selectedContainers: string[];
  onToggle: (container: string) => void;
}) {
  const selectedSet = useMemo(() => new Set(selectedContainers), [selectedContainers]);
  const active = selectedContainers.length !== containers.length;

  return (
    <Popover>
      <TooltipProvider delayDuration={200}>
        <Tooltip>
          <TooltipTrigger asChild>
            <PopoverTrigger asChild>
              <Button
                aria-label="Container filter"
                size="icon-sm"
                variant={active ? 'secondary' : 'outline'}
                className="h-7 w-7 rounded-full shadow-sm">
                <Funnel className="h-3.5 w-3.5" />
              </Button>
            </PopoverTrigger>
          </TooltipTrigger>
          <TooltipContent side="left">Container filter</TooltipContent>
        </Tooltip>
      </TooltipProvider>
      <PopoverContent align="end" side="left" className="w-64 p-2">
        <div className="px-2 pb-2 text-xs font-medium text-muted-foreground">Containers</div>
        <div className="max-h-64 overflow-auto">
          {containers.map((container) => {
            const color = getContainerSeriesColor(container);
            const selected = selectedSet.has(container);
            return (
              <button
                type="button"
                key={container}
                className="flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-accent"
                onClick={() => onToggle(container)}>
                <span
                  className={cn(
                    'flex size-4 shrink-0 items-center justify-center border',
                    selected && 'bg-primary text-primary-foreground',
                  )}>
                  {selected && <Check className="size-3" />}
                </span>
                <span className={cn('h-2 w-2 shrink-0 rounded-full', color.dot)} />
                <span className="truncate" title={container}>
                  {container}
                </span>
              </button>
            );
          })}
        </div>
      </PopoverContent>
    </Popover>
  );
}

const ROW_HEIGHT = 19.2;
const PADDING = 16;

// Measurements are indexed by displayed row. Appends keep them valid; replacing or filtering earlier rows may not.
function hasSamePrefix(previous: RenderedLogEntry[], next: RenderedLogEntry[]) {
  return (
    previous.length <= next.length &&
    previous.every((row, i) => {
      const other = next[i];
      return (
        row.html === other.html &&
        row.containerName === other.containerName &&
        row.timestamp === other.timestamp &&
        row.severity === other.severity
      );
    })
  );
}

export const LogViewer = memo(
  ({
    logs,
    emptyMessage = 'No logs available...',
    autoScroll = true,
    focusFirstError = false,
    lineLink,
    className,
    showTimestamps: initialShowTimestamps = false,
    wrapLines: initialWrapLines = true,
    timeStamps: enableTimestamps = false,
    allowWrap = false,
    onClear,
    enableSearch = true,
    onSearchOpen,
    renderToolbar,
    containerFilters,
    enableContainerFilter,
  }: LogViewerProps) => {
    const scrollRef = useRef<HTMLDivElement>(null);
    const [isAtBottom, setIsAtBottom] = useState(true);
    const [showTimestamps, setShowTimestamps] = useLocalStorage('log-viewer-show-timestamps', initialShowTimestamps);
    const [wrapLines, setWrapLines] = useLocalStorage('log-viewer-wrap-lines', initialWrapLines);
    const [excludedContainers, setExcludedContainers] = useState<string[]>([]);
    const [searchOpen, setSearchOpen] = useState(false);
    const [query, setQuery] = useState('');
    const [selectedLine, setSelectedLine] = useState(-1);
    const searchButtonRef = useRef<HTMLButtonElement>(null);

    // Defer heavy log updates so toggles / scroll stay responsive.
    const deferredLogs = useDeferredValue(logs);
    const containerFilteringEnabled = enableContainerFilter ?? Boolean(containerFilters?.length);

    const normalizedLogs = useMemo((): LogEntry[] => {
      if (!deferredLogs) return [];

      if (typeof deferredLogs === 'string') {
        return parseAnsiTerminalStream(deferredLogs).map((line) => ({ message: line }));
      }

      return deferredLogs.flatMap((log) => {
        if (typeof log === 'object' && log !== null) {
          return parseAnsiTerminalStream(log.message).map((line) => ({
            timestamp: log.timestamp,
            message: line,
            severity: log.severity,
          }));
        }

        return parseAnsiTerminalStream(String(log)).map((line) => ({ message: line }));
      });
    }, [deferredLogs]);

    const availableContainers = useMemo(() => {
      if (!containerFilteringEnabled) return [];

      const fromProps = (containerFilters ?? []).map((container) => container.trim()).filter(Boolean);
      if (fromProps.length > 0) {
        return Array.from(new Set(fromProps)).sort((a, b) => a.localeCompare(b));
      }

      const fromLogs = normalizedLogs
        .map((log) => parseLogContainerLabel(log.message).containerName)
        .filter((container): container is string => Boolean(container));

      return Array.from(new Set(fromLogs)).sort((a, b) => a.localeCompare(b));
    }, [containerFilteringEnabled, containerFilters, normalizedLogs]);

    const selectedContainers = useMemo(() => {
      const excluded = new Set(excludedContainers);
      return availableContainers.filter((container) => !excluded.has(container));
    }, [availableContainers, excludedContainers]);

    const selectedContainerSet = useMemo(() => new Set(selectedContainers), [selectedContainers]);

    const toggleContainerFilter = useCallback((container: string) => {
      setExcludedContainers((previous) =>
        previous.includes(container) ? previous.filter((excluded) => excluded !== container) : [...previous, container],
      );
    }, []);

    // Convert ANSI once per unique message, then cache.
    const renderedLogs = useMemo(() => {
      const ansiCache = new Map<string, string>();

      return normalizedLogs.map((log): RenderedLogEntry => {
        const parsed = containerFilteringEnabled ? parseLogContainerLabel(log.message) : { message: log.message };
        const formatted = formatLogMessage(parsed.message);
        const message = formatted.message;
        let html = ansiCache.get(message);
        if (html === undefined) {
          html = ansiConverter.toHtml(message);
          ansiCache.set(message, html);
        }
        return {
          ...log,
          message,
          containerName: parsed.containerName,
          html,
          severity: log.severity ?? formatted.severity,
        };
      });
    }, [containerFilteringEnabled, normalizedLogs]);

    const filteredLogs = useMemo(() => {
      if (!containerFilteringEnabled) return renderedLogs;
      if (availableContainers.length === 0) return renderedLogs;

      return renderedLogs.filter((log) => log.containerName && selectedContainerSet.has(log.containerName));
    }, [availableContainers.length, containerFilteringEnabled, renderedLogs, selectedContainerSet]);

    // eslint-disable-next-line react-hooks/incompatible-library
    const virtualizer = useVirtualizer({
      count: filteredLogs.length,
      getScrollElement: () => scrollRef.current,
      estimateSize: () => ROW_HEIGHT,
      overscan: 10,
      paddingStart: PADDING,
      paddingEnd: PADDING,
    });
    const rows = virtualizer.getVirtualItems();
    const totalSize = virtualizer.getTotalSize();
    const width = virtualizer.scrollRect?.width;

    const previousLayout = useRef<{ rows: RenderedLogEntry[]; wrap: boolean; timestamps: boolean; width?: number }>(
      null,
    );
    useLayoutEffect(() => {
      const previous = previousLayout.current;
      previousLayout.current = { rows: filteredLogs, wrap: wrapLines, timestamps: showTimestamps, width };
      if (!previous) return;
      const sameLayout =
        previous.width === width && previous.wrap === wrapLines && previous.timestamps === showTimestamps;
      if (sameLayout && hasSamePrefix(previous.rows, filteredLogs)) return;
      virtualizer.measure();
      virtualizer.getTotalSize();
      virtualizer.elementsCache.forEach((row) => virtualizer.measureElement(row));
    }, [virtualizer, wrapLines, showTimestamps, filteredLogs, width]);

    const search = enableSearch ? query.trim().toLowerCase() : '';
    const matches = useMemo(() => findMatches(filteredLogs, search), [filteredLogs, search]);
    const matchingRows = useMemo(() => new Set(matches), [matches]);
    const currentMatch = Math.max(0, matches.indexOf(selectedLine));

    const showMatch = (line: number) => {
      virtualizer.scrollToIndex(line, { align: 'center' });
      requestAnimationFrame(() =>
        scrollRef.current
          ?.querySelector(`[data-index="${line}"] mark`)
          ?.scrollIntoView({ block: 'nearest', inline: 'nearest' }),
      );
    };

    const revealCurrent = useEffectEvent(() => {
      if (matches.length > 0) showMatch(matches[currentMatch]);
    });
    useEffect(() => revealCurrent(), [search, matches.length]);

    const stepMatch = (direction: 1 | -1) => {
      if (matches.length === 0) return;
      const line = matches[(currentMatch + direction + matches.length) % matches.length];
      setSelectedLine(line);
      showMatch(line);
    };

    const closeSearch = () => {
      setSearchOpen(false);
      setQuery('');
      setSelectedLine(-1);
      searchButtonRef.current?.focus();
    };

    const handleScroll = () => {
      if (!scrollRef.current) return;
      const { scrollTop, scrollHeight, clientHeight } = scrollRef.current;
      setIsAtBottom(scrollHeight - scrollTop <= clientHeight + 50);
    };

    useLayoutEffect(() => {
      if (autoScroll && isAtBottom && !searchOpen && scrollRef.current) {
        scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
      }
    }, [filteredLogs.length, totalSize, autoScroll, isAtBottom, searchOpen, wrapLines, showTimestamps]);

    const linkedLine = lineLink?.line;
    useLayoutEffect(() => {
      if (linkedLine && linkedLine <= filteredLogs.length)
        virtualizer.scrollToIndex(linkedLine - 1, { align: 'center' });
    }, [linkedLine, filteredLogs.length, virtualizer]);

    const focusedError = useRef(false);
    useLayoutEffect(() => {
      if (linkedLine || !focusFirstError || focusedError.current || !scrollRef.current) return;
      const line = filteredLogs.findIndex((entry) => entry.severity === 'error');
      if (line < 0) return;
      focusedError.current = true;
      virtualizer.scrollToIndex(line, { align: 'center' });
    }, [filteredLogs, focusFirstError, linkedLine, virtualizer]);

    const hasActions = enableSearch || enableTimestamps || availableContainers.length > 0 || allowWrap || !!onClear;

    const searchBox = searchOpen && (
      <LogSearch
        inline={!!renderToolbar}
        query={query}
        current={currentMatch}
        total={matches.length}
        onQueryChange={setQuery}
        onStep={stepMatch}
        onClose={closeSearch}
      />
    );
    const controls = (
      <>
        {enableTimestamps && (
          <QuickAction
            inline={!!renderToolbar}
            label="Timestamps"
            icon={<Timer className="h-3.5 w-3.5" />}
            active={showTimestamps}
            onClick={() => setShowTimestamps(!showTimestamps)}
          />
        )}
        {availableContainers.length > 0 && (
          <LogContainerFilter
            containers={availableContainers}
            selectedContainers={selectedContainers}
            onToggle={toggleContainerFilter}
          />
        )}
        {allowWrap && (
          <QuickAction
            inline={!!renderToolbar}
            label="Wrap Lines"
            icon={<WrapText className="h-3.5 w-3.5" />}
            active={wrapLines}
            onClick={() => setWrapLines(!wrapLines)}
          />
        )}
        {onClear && (
          <QuickAction
            inline={!!renderToolbar}
            label="Clear Console"
            icon={<Eraser className="h-3.5 w-3.5" />}
            onClick={onClear}
          />
        )}
        {enableSearch && (
          <div className="relative">
            {!renderToolbar && searchBox}
            <QuickAction
              inline={!!renderToolbar}
              ref={searchButtonRef}
              label="Search logs"
              icon={<Search className="h-3.5 w-3.5" />}
              active={searchOpen}
              onClick={() => {
                if (searchOpen) closeSearch();
                else {
                  setSearchOpen(true);
                  onSearchOpen?.();
                }
              }}
            />
          </div>
        )}
      </>
    );

    return (
      <>
        {renderToolbar?.(controls)}
        {renderToolbar && searchBox}
        <div data-slot="log-viewer" className="grid h-full min-w-0 overflow-hidden rounded-md border text-xs">
          <div
            ref={scrollRef}
            onScroll={handleScroll}
            className={cn('col-start-1 row-start-1 min-h-0 min-w-0 max-h-150 overflow-auto', className)}>
            <div
              className={cn('pl-4', hasActions && !renderToolbar ? 'pr-14' : 'pr-4', !wrapLines && 'w-max min-w-full')}>
              {renderedLogs.length > 0 ? (
                <>
                  <div style={{ height: rows[0]?.start ?? 0 }} aria-hidden />
                  {rows.map(({ index }) => (
                    <LogRow
                      key={index}
                      ref={virtualizer.measureElement}
                      index={index}
                      log={filteredLogs[index]}
                      lineLink={lineLink}
                      showTimestamps={showTimestamps}
                      wrapLines={wrapLines}
                      query={matchingRows.has(index) ? search : ''}
                      active={index === matches[currentMatch]}
                    />
                  ))}
                  <div style={{ height: totalSize - (rows.at(-1)?.end ?? 0) }} aria-hidden />
                </>
              ) : (
                <div className="py-4 text-muted-foreground italic">{emptyMessage}</div>
              )}
            </div>
          </div>
          {!renderToolbar && hasActions && (
            <div className="relative col-start-1 row-start-1 mr-1 flex flex-col gap-2 self-start justify-self-end p-2">
              {controls}
            </div>
          )}
        </div>
      </>
    );
  },
);
LogViewer.displayName = 'LogViewer';
function parseAnsiTerminalStream(rawText: string): string[] {
  if (!rawText) return [];

  // eslint-disable-next-line no-control-regex
  let cleanText = rawText.replace(/\x1b\[\?25[lh]/g, '').replace(/\?25[lh]/g, '');

  // Heal stripped Docker Compose cursor controls (e.g., AG[+] or G[+])
  // We capture any number of 'A' tokens (Cursor Up) followed by 'G' (Carriage Return)
  // right before the '[+]' progress block, and restore them to standard terminal controls.
  cleanText = cleanText.replace(/(^|[^\d[])(A*)G(?=\s*\[\+\])/g, (_, prefix, cursorUpChars) => {
    const structuralUps = '\x1b[A'.repeat(cursorUpChars.length);
    return prefix + structuralUps + '\r';
  });
  cleanText = collapseDockerComposeFrames(cleanText);

  const lines: string[] = [];
  let cursorLine = 0;

  // eslint-disable-next-line no-control-regex
  const tokens = cleanText.split(/(\r|\n|\x1b\[\d*A|\x1b\[\d*G)/);

  for (const token of tokens) {
    if (!token) continue;

    if (token === '\n') {
      cursorLine++;
      if (cursorLine >= lines.length) {
        lines.push('');
      }
    } else if (token === '\r' || (token.startsWith('\x1b[') && token.endsWith('G'))) {
      if (lines[cursorLine] !== undefined) {
        lines[cursorLine] = '';
      }
    } else if (token.startsWith('\x1b[') && token.endsWith('A')) {
      // eslint-disable-next-line no-control-regex
      const match = token.match(/\x1b\[(\d+)A/);
      const count = match ? parseInt(match[1], 10) : 1;
      cursorLine = Math.max(0, cursorLine - count);
    } else {
      if (lines[cursorLine] === undefined) {
        while (lines.length <= cursorLine) lines.push('');
      }
      lines[cursorLine] = token;
    }
  }

  while (lines.length > 0 && lines[lines.length - 1].trim() === '') {
    lines.pop();
  }

  return lines.map((line) => line.trimEnd());
}

function collapseDockerComposeFrames(value: string) {
  const output: string[] = [];
  let composeHeader: string | undefined;
  let composeRows = new Map<string, string>();

  const flushComposeFrame = () => {
    if (!composeHeader) return;
    output.push(composeHeader);
    output.push(...composeRows.values());
    composeHeader = undefined;
    composeRows = new Map<string, string>();
  };

  for (const rawLine of value.split('\n')) {
    const line = removeCursorControls(rawLine).trimEnd();
    const plainLine = stripAnsiCodes(line).trim();
    if (!plainLine) {
      continue;
    }

    if (plainLine.startsWith('[+]')) {
      composeHeader = line;
      continue;
    }

    const composeResourceKey = composeHeader ? getDockerComposeResourceKey(plainLine) : undefined;
    if (composeResourceKey) {
      composeRows.set(composeResourceKey, line);
      continue;
    }

    flushComposeFrame();
    output.push(line);
  }

  flushComposeFrame();
  return output.join('\n');
}

function getDockerComposeResourceKey(value: string) {
  const match = value.match(/\b(Container|Network|Volume|Image|Service)\s+(\S+)/);
  return match ? `${match[1]} ${match[2]}` : undefined;
}

function formatLogMessage(message: string): { message: string; severity?: LogSeverity } {
  const plainMessage = stripAnsiCodes(message).trim();
  if (isTaskSuccessMessage(plainMessage)) {
    return { message, severity: 'success' };
  }
  const levelMatch = plainMessage.match(/\blevel=(debug|info|warning|warn|error|fatal|panic)\b/i);
  if (!levelMatch) return { message };

  const msg = parseLogfmtMessageValue(plainMessage);
  if (!msg) return { message };

  const level = levelMatch[1].toLowerCase();
  if (level === 'warning' || level === 'warn') {
    return { message: msg, severity: 'warning' };
  }

  if (level === 'error' || level === 'fatal' || level === 'panic') {
    return { message: msg, severity: 'error' };
  }

  if (level === 'info') {
    return { message: msg, severity: 'info' };
  }

  return { message: msg };
}

function isTaskSuccessMessage(message: string): boolean {
  return (
    message === 'Stack is now running.' ||
    message === 'Deployment is now running.' ||
    message === 'Deployment updated and remains stopped.' ||
    message === 'Stack rolled back successfully.' ||
    message === 'Stack applied successfully.'
  );
}

function parseLogfmtMessageValue(value: string): string | undefined {
  const quoted = value.match(/\bmsg="((?:\\.|[^"\\])*)"/);
  if (quoted) {
    return quoted[1].replace(/\\"/g, '"').replace(/\\\\/g, '\\').replace(/\\n/g, '\n').replace(/\\t/g, '\t');
  }

  const unquoted = value.match(/\bmsg=([^\s].*)$/);
  return unquoted?.[1]?.trim();
}

function removeCursorControls(value: string) {
  return (
    value
      // eslint-disable-next-line no-control-regex
      .replace(/\x1b\[\d*[AG]/g, '')
      .replace(/\r/g, '')
      // Some malformed stream chunks can leave a stripped cursor-column sequence as ESC[0[+].
      // eslint-disable-next-line no-control-regex
      .replace(/\x1b\[\d*(?=\[\+\])/, '')
  );
}

function stripAnsiCodes(value: string) {
  // eslint-disable-next-line no-control-regex
  return value.replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, '');
}
