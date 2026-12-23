import { useCopyToClipboard } from '@/hooks/useCopyToClipboard';
import { cn } from '@/lib/utils';
import { CheckCheck, Clipboard } from 'lucide-react';

export const CopyToClipboard = ({
  textToCopy,
  copyLabel,
  transform,
  groupClassName,
  textClassName,
}: {
  textToCopy: string;
  copyLabel?: string;
  transform?: (text: string) => string;
  groupClassName?: string;
  textClassName?: string;
}) => {
  const [copyCmd, setCopyCmd] = useCopyToClipboard(3000);

  return (
    <div className={cn('flex gap-0.5 items-center group min-w-0', groupClassName)}>
      <div className={cn('truncate whitespace-nowrap overflow-hidden', textClassName)} title={textToCopy}>
        {transform ? transform(textToCopy) : textToCopy}
      </div>

      <button
        type="button"
        aria-label={copyLabel ?? 'Copy to clipboard'}
        title={copyLabel}
        className={cn(
          'shrink-0 rounded-full p-1.5 max-md:p-2.5 hover:bg-foreground/10',
          copyCmd
            ? 'visible'
            : '[@media(hover:hover)]:opacity-0 group-hover:opacity-100 group-hover/rowid:opacity-100 focus-visible:opacity-100',
        )}
        onClick={() => setCopyCmd(textToCopy)}>
        {copyCmd ? (
          <CheckCheck className="w-3 h-3 text-status-success" />
        ) : (
          <Clipboard className="w-3 h-3 text-primary" />
        )}
      </button>
    </div>
  );
};
