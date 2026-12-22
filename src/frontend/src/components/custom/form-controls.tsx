import { useId, useLayoutEffect, useRef, useState } from 'react';
import { Minus, Plus } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { cn } from '@/lib/utils';
import { DescribedSelect, type DescribedOption } from './described-select';
import { useFormFieldAccessibility } from './form-field-accessibility';

export function FieldSegmentedControl<T extends string>({
  value,
  options,
  onChange,
  disabled,
  placeholder,
  'aria-label': label,
}: {
  value?: T | null;
  options: readonly DescribedOption<T>[];
  onChange: (value: T) => void;
  disabled?: boolean;
  placeholder?: string;
  'aria-label'?: string;
}) {
  const field = useFormFieldAccessibility();
  const container = useRef<HTMLDivElement>(null);
  const choices = useRef<HTMLDivElement>(null);
  const [collapsed, setCollapsed] = useState(false);
  const descriptionId = useId();
  const accessibility = {
    'aria-label': label ?? field?.label,
    'aria-describedby': field?.describedBy,
    'aria-invalid': field?.invalid || undefined,
  };

  // Measure the actual labels, including icons and the user's font and density.
  // Keep the row measurable while the select is visible so either width can change.
  useLayoutEffect(() => {
    const outer = container.current;
    const inner = choices.current;
    if (!outer || !inner) return;
    const measure = () => setCollapsed(inner.offsetWidth > outer.clientWidth);
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(outer);
    observer.observe(inner);
    return () => observer.disconnect();
  }, []);

  return (
    <div ref={container} className="relative min-w-0">
      <div
        className={collapsed ? 'invisible absolute inset-0 overflow-hidden' : undefined}
        aria-hidden={collapsed || undefined}
        inert={collapsed}>
        <div ref={choices} className="flex w-max">
          <SegmentedControl
            {...accessibility}
            size="form"
            value={value ?? ''}
            disabled={disabled || collapsed}
            onValueChange={(next) => onChange(next as T)}
            options={options.map(({ value, label, icon: Icon, description, disabled }, i) => ({
              value,
              disabled,
              label: (
                <>
                  {Icon && <Icon aria-hidden className="size-3.5" />}
                  {label}
                </>
              ),
              title: typeof description === 'string' ? description : undefined,
              describedBy: description ? descriptionId + i : undefined,
            }))}
          />
        </div>
        {options.map(
          ({ description, value }, i) =>
            description && (
              <span className="sr-only" key={value} id={descriptionId + i}>
                {description}
              </span>
            ),
        )}
      </div>
      {collapsed && (
        <DescribedSelect
          {...accessibility}
          className="w-full"
          disabled={disabled}
          options={options}
          value={value ?? undefined}
          onValueChange={onChange}
          placeholder={placeholder ?? 'Select a value...'}
        />
      )}
    </div>
  );
}

type NumberProps = {
  id?: string;
  value?: number | '' | null;
  onChange: (value: number | undefined) => void;
  min?: number;
  max?: number;
  step?: number | 'any';
  placeholder?: string;
  disabled?: boolean;
  required?: boolean;
  'aria-label'?: string;
  'aria-describedby'?: string;
  'aria-invalid'?: boolean;
} & (
  | { stepper: true; unit?: never; alternateUnit?: never }
  | { stepper?: false; unit: string; alternateUnit?: { label: string; factor: number } }
);

// All values and bounds crossing this boundary use the form's original unit.
export function FieldNumber({
  value,
  onChange,
  min,
  max,
  step = 1,
  stepper,
  unit,
  alternateUnit,
  disabled,
  'aria-label': label,
  'aria-describedby': describedBy,
  'aria-invalid': invalid,
  ...input
}: NumberProps) {
  const field = useFormFieldAccessibility();
  const unitId = useId();
  const [alternate, setAlternate] = useState(false);
  const scale = alternate && alternateUnit ? alternateUnit.factor : 1;
  const name = label ?? field?.label;
  const empty = value == null || value === '';
  const count = empty ? 0 : value;
  const increment = step === 'any' ? 1 : step;
  const adjust = (direction: 1 | -1) => {
    const next = (direction > 0 ? Math.floor(count) : Math.ceil(count)) + direction * increment;
    onChange(Math.max(min ?? -Infinity, Math.min(max ?? Infinity, next)));
  };
  const button = (direction: 1 | -1) => {
    const increase = direction === 1;
    const Icon = increase ? Plus : Minus;
    return (
      <Button
        type="button"
        size="icon"
        variant="ghost"
        className={cn('h-full w-8 shrink-0 rounded-none text-muted-foreground', increase ? 'border-l' : 'border-r')}
        disabled={disabled || (increase ? max != null && count >= max : min != null && count <= min)}
        aria-label={`${increase ? 'Increase' : 'Decrease'} ${name ?? 'value'}`}
        onClick={() => adjust(direction)}>
        <Icon className="size-3.5" />
      </Button>
    );
  };

  return (
    <div
      data-slot="field-number"
      className={cn(
        'flex h-(--control-height) w-full min-w-0 items-center overflow-hidden rounded-md inset-ring inset-ring-input text-foreground focus-within:ring-1 focus-within:ring-ring has-[input:disabled]:opacity-50',
        stepper ? 'max-w-44' : 'max-w-lg',
      )}>
      {stepper && button(-1)}
      <Input
        {...input}
        type="number"
        disabled={disabled}
        className={cn(
          'h-full min-w-0 flex-1 rounded-none border-0 shadow-none tabular-nums focus-visible:ring-0 [appearance:textfield] [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none',
          stepper && 'px-1 text-center',
        )}
        aria-label={name}
        aria-invalid={invalid ?? (field?.invalid || undefined)}
        aria-describedby={describedBy ?? ([field?.describedBy, unit && unitId].filter(Boolean).join(' ') || undefined)}
        value={empty ? '' : value / scale}
        min={min == null ? undefined : min / scale}
        max={max == null ? undefined : max / scale}
        step={step === 'any' ? step : step / scale}
        onChange={(event) => {
          const el = event.currentTarget;
          onChange(el.value === '' ? undefined : el.valueAsNumber * scale);
        }}
      />
      {stepper && button(1)}
      {alternateUnit ? (
        <select
          className="h-full shrink-0 border-l bg-muted/40 px-2 text-xs text-muted-foreground focus-visible:outline-ring"
          aria-label={`${name} unit`}
          disabled={disabled}
          value={alternate ? alternateUnit.label : unit}
          onChange={(event) => setAlternate(event.target.value === alternateUnit.label)}>
          <option>{unit}</option>
          <option>{alternateUnit.label}</option>
        </select>
      ) : null}
      {unit && (
        <span id={unitId} className={alternateUnit ? 'sr-only' : 'shrink-0 pr-3 text-xs text-muted-foreground'}>
          {alternate && alternateUnit ? alternateUnit.label : unit}
        </span>
      )}
    </div>
  );
}
