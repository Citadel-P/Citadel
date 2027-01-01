import type { ReactNode } from 'react';
import { typeLabel } from '@/lib/parameters';
import { FieldSelect } from '@/components/custom/form-builder';
import { Plus, X } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Textarea } from '@/components/ui/textarea';

export function ParameterField({
  name,
  type,
  required,
  action,
  children,
}: {
  name: string;
  type: string;
  required?: boolean;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="min-w-0 space-y-1.5">
      <div className="flex min-h-6 items-center gap-2">
        <code className="break-all font-medium">{name}</code>
        {required && (
          <span className="-ml-1 text-destructive" aria-label="Required">
            *
          </span>
        )}
        <span className="shrink-0 text-xs text-muted-foreground">{typeLabel(type)}</span>
        {action && <div className="ml-auto shrink-0 text-xs text-muted-foreground">{action}</div>}
      </div>
      {children}
    </div>
  );
}

export function ParameterValue({
  disabled,
  savedDefault,
  name,
  type,
  value,
  placeholder,
  onChange,
  onBlur,
}: {
  disabled?: boolean;
  savedDefault?: boolean;
  name: string;
  type: string;
  value: unknown;
  placeholder?: string;
  onChange: (value: string | number | boolean | string[]) => void;
  onBlur?: () => void;
}) {
  if (type === 'boolean') {
    return (
      <FieldSelect
        aria-label={name}
        value={typeof value === 'boolean' ? String(value) : savedDefault ? 'default' : ''}
        disabled={disabled}
        placeholder="Choose a value"
        options={[
          ...(savedDefault ? [{ label: 'Saved default', value: 'default' }] : []),
          { label: 'True', value: 'true' },
          { label: 'False', value: 'false' },
        ]}
        onChange={(v) => onChange(v === 'default' ? '' : v === 'true')}
      />
    );
  }
  if (type === 'number') {
    return (
      <Input
        disabled={disabled}
        aria-label={name}
        step="any"
        type="number"
        placeholder={placeholder}
        value={typeof value === 'number' ? value : ''}
        onBlur={onBlur}
        onChange={(e) => onChange(e.target.value ? Number(e.target.value) : '')}
      />
    );
  }
  if (type === 'string') {
    return (
      <Textarea
        disabled={disabled}
        aria-label={name}
        rows={1}
        className="min-h-8 max-h-32 resize-none py-1.5"
        placeholder={placeholder}
        value={typeof value === 'string' ? value : ''}
        onBlur={onBlur}
        onChange={(e) => onChange(e.target.value)}
      />
    );
  }
  if (type !== 'string[]') return null;
  const values = Array.isArray(value) ? value : [];
  return (
    <div className="space-y-1">
      {values.map((entry, i) => (
        <div key={i} className="flex items-center gap-1">
          <Textarea
            disabled={disabled}
            rows={1}
            className="min-h-8 max-h-32 resize-none py-1.5"
            aria-label={name + ' item ' + (i + 1)}
            value={typeof entry === 'string' ? entry : ''}
            onChange={(e) => onChange(values.map((v, j) => (i === j ? e.target.value : v)))}
          />
          <Button
            type="button"
            size="icon-xs"
            disabled={disabled}
            variant="ghost"
            aria-label={'Remove ' + name + ' item ' + (i + 1)}
            onClick={() => onChange(values.filter((_, j) => i !== j))}>
            <X />
          </Button>
        </div>
      ))}
      <Button
        type="button"
        size="xs"
        variant="outline"
        disabled={disabled || values.length >= 64}
        onClick={() => onChange([...values, ''])}>
        <Plus /> Add item
      </Button>
    </div>
  );
}
