import { useFormFieldAccessibility } from './form-field-accessibility';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip';
import { HelpCircle, Plus, Trash2 } from 'lucide-react';

export interface KVPair {
  key: string;
  value: string;
}

export function KeyValuePairInput({
  label,
  value,
  onChange,
  addButtonLabel = 'Add option',
  keyPlaceHolder = 'com.example.key',
  valuePlaceHolder = 'value',
  helpText,
}: {
  label?: string;
  value: KVPair[];
  onChange: (next: KVPair[]) => void;
  addButtonLabel?: string;
  keyPlaceHolder?: string;
  valuePlaceHolder?: string;
  helpText?: string;
}) {
  const accessibility = useFormFieldAccessibility();
  const updateField = (index: number, field: 'key' | 'value', val: string) => {
    const next = [...value];
    next[index] = { ...next[index], [field]: val };
    onChange(next);
  };

  const remove = (index: number) => {
    const next = [...value];
    next.splice(index, 1);
    onChange(next);
  };

  const append = () => {
    onChange([...(value ?? []), { key: '', value: '' }]);
  };

  return (
    <div
      role="group"
      aria-label={label ?? accessibility?.label}
      aria-describedby={accessibility?.describedBy}
      className="@container/pairs min-w-0">
      {(label || helpText) && (
        <div className="flex items-center gap-1 mb-2">
          {label && <Label className="text-sm font-normal">{label}</Label>}

          {helpText && (
            <TooltipProvider>
              <Tooltip>
                <TooltipTrigger asChild>
                  <HelpCircle className="w-3.5 h-3.5 text-muted-foreground cursor-pointer" />
                </TooltipTrigger>
                <TooltipContent side="top">{helpText}</TooltipContent>
              </Tooltip>
            </TooltipProvider>
          )}
        </div>
      )}
      <div className="space-y-2">
        {value.map((pair, idx) => (
          <div key={idx} className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-2">
            <div className="grid min-w-0 gap-2 @md/pairs:grid-cols-2">
              {(['key', 'value'] as const).map((field) => (
                <div key={field} className="flex min-w-0 items-stretch">
                  <span className="flex w-14 shrink-0 items-center justify-center rounded-l-sm border border-r-0 border-input bg-muted/40 text-xs text-muted-foreground">
                    {field === 'key' ? 'Key' : 'Value'}
                  </span>
                  <Input
                    aria-label={`${field === 'key' ? 'Key' : 'Value'} ${idx + 1}`}
                    placeholder={field === 'key' ? keyPlaceHolder : valuePlaceHolder}
                    className="h-(--control-height) min-w-0 rounded-l-none"
                    value={pair[field]}
                    onChange={(e) => updateField(idx, field, e.target.value)}
                  />
                </div>
              ))}
            </div>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label={`Remove pair ${idx + 1}`}
              className="text-muted-foreground hover:text-destructive"
              onClick={() => remove(idx)}>
              <Trash2 className="size-4" />
            </Button>
          </div>
        ))}
        <Button type="button" variant="outline" size="sm" onClick={append}>
          <Plus className="size-3.5" /> {addButtonLabel}
        </Button>
      </div>
    </div>
  );
}
