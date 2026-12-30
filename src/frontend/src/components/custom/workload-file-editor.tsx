import type { composeVariables } from '@/lib/compose-files';
import type { MonacoDiagnostic, SupportedLanguage } from '@/lib/monaco';
import { useEffect, useRef, type ReactNode, type ComponentProps } from 'react';
import type { editor as Monaco } from 'monaco-editor';
import { BindingKindBadge } from './binding-kind-badge';
import { VariableReferences } from './file-binding-review';
import { Download, Maximize2, Minimize2, type LucideIcon } from 'lucide-react';
import { ActiveIndicator } from '@/components/ui/active-indicator';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

const languages: Record<string, SupportedLanguage> = {
  yml: 'yaml',
  yaml: 'yaml',
  json: 'json',
  ini: 'ini',
  sh: 'shell',
  xml: 'xml',
  js: 'javascript',
  ts: 'typescript',
  md: 'markdown',
  dockerfile: 'dockerfile',
  ps1: 'powershell',
  cs: 'csharp',
};

export function languageFor(path: string): SupportedLanguage {
  const extension = path.toLowerCase().split(/[/.]/).pop()!;
  return Object.hasOwn(languages, extension) ? languages[extension] : 'plaintext';
}

// Monaco selects the Compose schema by URI. Scope models to one editor and
// use opaque IDs for attachments so host paths never become model identifiers.
export function fileEditorModelPath(scope: string, id = 'compose.yaml') {
  return `file:///citadel-${encodeURIComponent(scope)}/${id}`;
}

export function composeEditorProps(review: ReturnType<typeof composeVariables>, extra?: MonacoDiagnostic[]) {
  return {
    diagnostics: extra?.length ? [...review.diagnostics, ...extra] : review.diagnostics,
    completionItems: review.items,
    completionItemDetail: 'Citadel variable or secret',
    completionMode: 'variable' as const,
  };
}

type FileTab = {
  name: string;
  icon: LucideIcon;
  label?: string;
  selected: boolean;
  disabled?: boolean;
  hint?: string;
  dirty?: boolean;
  encrypted?: boolean;
  status?: ReactNode;
};

export function WorkloadFileTabs({
  tabs,
  onSelect,
  className,
}: {
  tabs: FileTab[];
  onSelect: (index: number) => void;
  className?: string;
}) {
  const active = tabs.findIndex((tab) => tab.selected);
  const tabList = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const list = tabList.current;
    const tab = list?.querySelector<HTMLElement>('[aria-pressed=true]');
    if (!list || !tab) return;
    const left = tab.offsetLeft;
    if (left < list.scrollLeft) list.scrollLeft = left;
    else if (left + tab.offsetWidth > list.scrollLeft + list.clientWidth)
      list.scrollLeft = left + tab.offsetWidth - list.clientWidth;
  }, [active, tabs.length]);
  return (
    <div
      ref={tabList}
      role="group"
      aria-label="Project files"
      className={cn('relative flex overflow-x-auto border-b bg-muted/20 px-1', className)}>
      <ActiveIndicator variant="underline" activeSelector='[data-active="true"]' />
      {tabs.map(({ name, icon: Icon, selected, dirty, encrypted, label, disabled, hint, status }, i) => (
        <Button
          key={i}
          type="button"
          size="sm"
          variant="ghost"
          data-active={selected}
          aria-pressed={selected}
          aria-label={label ?? name}
          disabled={disabled}
          aria-description={encrypted ? ['SOPS encrypted', hint].filter(Boolean).join(' · ') : hint}
          title={hint ? `${name} — ${hint}` : name}
          onClick={() => onSelect(i)}
          className={cn(
            'h-10 max-w-64 rounded-none font-normal text-muted-foreground transition-colors hover:bg-muted/30 hover:text-foreground focus-visible:ring-inset',
            'disabled:pointer-events-auto disabled:cursor-not-allowed disabled:hover:bg-transparent disabled:hover:text-muted-foreground',
            selected && 'font-medium text-foreground hover:bg-transparent',
          )}>
          <Icon className="size-3.5" />
          <span className="truncate">{name}</span>
          {encrypted && <BindingKindBadge kind="Encrypted file" label="SOPS" />}
          {status || (dirty && <span className="size-1.5 shrink-0 rounded-full bg-primary" title="Unsaved changes" />)}
        </Button>
      ))}
    </div>
  );
}

export function FileEditorToolbar({
  className,
  environment,
  expanded,
  toggle,
  download,
  children,
  actions,
}: {
  className?: string;
  environment?: boolean;
  expanded: boolean;
  toggle?: () => void;
  download?: () => void;
  children: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className={cn('flex min-h-12 flex-wrap items-center gap-x-2 gap-y-1 px-3 py-2 text-xs', className)}>
      {children}
      <div
        className={cn(
          'flex items-center gap-0.5 text-muted-foreground empty:hidden',
          environment ? 'border-l pl-2' : 'ml-auto',
        )}>
        {download && (
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label="Download file"
            title="Download file"
            onClick={download}>
            <Download />
          </Button>
        )}
        {toggle && (
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label={expanded ? 'Collapse editor' : 'Expand editor'}
            title={expanded ? 'Collapse editor' : 'Expand editor'}
            onClick={toggle}>
            {expanded ? <Minimize2 /> : <Maximize2 />}
          </Button>
        )}
        {actions}
      </div>
    </div>
  );
}

export function FileEditorPane({
  expanded,
  children,
  references,
  editor,
}: {
  expanded: boolean;
  children: ReactNode;
  references?: Omit<ComponentProps<typeof VariableReferences>, 'goTo'>;
  editor?: Monaco.IStandaloneCodeEditor;
}) {
  return (
    <>
      <div className={cn('border-t', expanded && 'h-[75dvh] min-h-[340px]')}>{children}</div>
      {references && (
        <VariableReferences
          {...references}
          goTo={(line) => {
            editor?.setPosition({ lineNumber: line, column: 1 });
            editor?.revealLineInCenter(line);
            editor?.focus();
          }}
        />
      )}
    </>
  );
}

export function downloadText(path: string, content: string) {
  const link = document.createElement('a');
  link.href = URL.createObjectURL(new Blob([content], { type: 'text/plain' }));
  link.download = path.split('/').pop() || 'file';
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}
