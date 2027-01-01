import { Tooltip, TooltipTrigger, TooltipContent } from '@/components/ui/tooltip';
import { ResourceFormActionContext } from '@/lib/context/resource-form';
import { toast } from 'sonner';
import { maskFormSecrets, sanitizeDraft, useFormDraftKey, useDraftUnloadWarning } from '@/lib/form-drafts';
import { notifyRequestError } from '@/lib/request-error';
import React, { useMemo, useState, useCallback, useRef, memo, Ref, useEffect } from 'react';
import {
  FormNavigationIcon,
  FormSidebar,
  type FormNavigationItem,
  type FormNavigationSection,
  type FormNavigationHint,
} from './form-navigation';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Loader2, Eye, Plus, RotateCcw, Save, X, CircleAlert } from 'lucide-react';
import { Dialog, DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { MonacoDiff } from '@/lib/monaco';
import { fromNow } from '@/lib/dayjs.helper';
import { Switch } from '../ui/switch';
import { Label } from '../ui/label';
import { cn } from '@/lib/utils';
import { Textarea } from '../ui/textarea';
import { MarkdownDescriptionEditor } from './markdown-description';
import { Slider } from '../ui/slider';
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectSeparator,
  SelectTrigger,
  SelectValue,
} from '../ui/select';
import { DescribedSelect } from './described-select';
import { FieldSegmentedControl } from './form-controls';
export { FieldNumber, FieldSegmentedControl } from './form-controls';
import { LicenseFeatureIndicator, LicensedFeatureLabel, type LicenseEdition } from './license-feature-indicator';
import { FormFieldAccessibilityContext, useFormFieldAccessibility } from './form-field-accessibility';

// Expanded field editors can present the same validated action as the compact form bar.
export const FormSaveControl = React.createContext<React.ReactNode>(null);

type Primitive = string | number | boolean | bigint | symbol | null | undefined | Date;

// Produces: "name" | "type" | "configuration" | "configuration.pat" | ...
export type Path<T> = T extends Primitive
  ? never
  : {
      [K in keyof T & string]: T[K] extends Primitive ? K : T[K] extends Array<any> ? K : K | `${K}.${Path<T[K]>}`;
    }[keyof T & string];

export interface FieldConfig<T> {
  navigation?: FormNavigationHint;
  id?: string;
  dirtyKey?: string;
  /** Value shown for an unset field, used only when comparing edits. */
  dirtyDefault?: Primitive;
  key: Path<T>;
  label: string;
  ariaLabel?: string;
  labelSuffix?: React.ReactNode;
  required?: boolean;
  placeholder?: string;
  description?: React.ReactElement | string;
  /** Show a short text hint beside the label when the form has room. */
  inlineDescription?: boolean;
  requiredLicense?: LicenseEdition;
  disabled?: boolean;
  ignoreFormDisabled?: boolean;
  validate?: (value: any) => string | null;
  hideValidationMessage?: boolean;
  /** Settings are saved by default. Set false for opaque secret fields. */
  persistDraft?: boolean;
  render: (value: any, set: FieldChange<T>) => React.ReactNode;
}

export interface FieldItemConfig<T> {
  kind: 'field';
  field: FieldConfig<T>;
}

interface RowLayout {
  columns?: 'equal' | 'narrow-first';
  gap?: string;
  className?: string;
}

export interface RowFieldConfig<T> extends RowLayout {
  kind: 'row';
  id: string;
  fields: FieldConfig<T>[];
}

export interface GroupFieldConfig<T> {
  navigation?: FormNavigationHint;
  kind: 'group';
  id: string;
  label: string;
  title?: React.ReactNode;
  description?: React.ReactElement | string;
  requiredLicense?: LicenseEdition;
  items: Array<FieldItemConfig<T> | RowFieldConfig<T>>;
  direction?: 'vertical' | 'horizontal';
}

export interface SectionConfig<T> {
  title?: string;
  items: SectionItemConfig<T>[];
}

export type FormSchema<T> = Record<string, SectionConfig<T>>;
export type SectionItemConfig<T> = FieldItemConfig<T> | GroupFieldConfig<T> | RowFieldConfig<T>;
export type FieldChange<T> = (partial: Partial<T> | ((prev: Partial<T>) => Partial<T>)) => void;

interface FieldShellProps {
  label: string;
  ariaLabel?: string;
  labelSuffix?: React.ReactNode;
  headingClassName?: string;
  headingIcon?: FormNavigationHint['icon'];
  paired?: boolean;
  hideLabel?: boolean;
  required?: boolean;
  description?: React.ReactElement | string;
  inlineDescription?: boolean;
  requiredLicense?: LicenseEdition;
  edited: boolean;
  error?: string | null;
  hideValidationMessage?: boolean;
  touched: boolean;
  children: React.ReactNode;
}

interface StoredDraft<T> {
  version?: string | number;
  update: Partial<T>;
  savedAt: string;
}

/* -------------------------------------------------------------------------- */
/*                               Schema helpers                               */
/* -------------------------------------------------------------------------- */

export function defineField<T, K extends Path<T> = Path<T>>(
  config: Omit<FieldConfig<T>, 'key'> & { key: K },
): FieldItemConfig<T> {
  return {
    kind: 'field',
    field: config,
  };
}

export function defineRowField<T>(
  config: Omit<RowFieldConfig<T>, 'kind' | 'fields'> & {
    fields: Array<FieldItemConfig<T> | FieldConfig<T>>;
  },
): RowFieldConfig<T> {
  return {
    ...config,
    kind: 'row',
    fields: config.fields.map((field) => ('kind' in field ? field.field : field)),
  };
}

export function defineGroupField<T>(config: Omit<GroupFieldConfig<T>, 'kind'>): GroupFieldConfig<T> {
  return {
    ...config,
    kind: 'group',
    direction: config.direction ?? 'vertical',
  };
}

export function defineSection<T>(config: SectionConfig<T>): SectionConfig<T> {
  return config;
}

/* -------------------------------------------------------------------------- */
/*                               Shell components                             */
/* -------------------------------------------------------------------------- */

const descriptionClass = 'text-xs leading-5 text-muted-foreground';
const sectionIconClass =
  '-ml-5 mr-1 size-4 shrink-0 text-muted-foreground group-data-[form-section-current=true]/form-section:text-primary motion-safe:transition-colors sm:-ml-6 sm:mr-2';

function FormFieldRow({ columns = 'equal', gap, className, children }: React.PropsWithChildren<RowLayout>) {
  return (
    <div className="@container/fields min-w-0">
      <div
        className={cn(
          'grid grid-cols-1 [&>:only-child]:col-span-full @2xl/fields:[&_.max-w-lg]:max-w-full',
          columns === 'equal' && '@2xl/fields:grid-cols-2',
          columns === 'narrow-first' && '@2xl/fields:grid-cols-[minmax(0,7fr)_minmax(0,13fr)]',
          gap ?? 'gap-4',
          className,
        )}>
        {children}
      </div>
    </div>
  );
}

function EditedLabel() {
  return <span className="ml-auto shrink-0 text-2xs font-normal text-primary">Edited</span>;
}

function FieldShell({
  label,
  ariaLabel,
  labelSuffix,
  headingClassName,
  headingIcon: HeadingIcon,
  paired,
  hideLabel = false,
  required,
  description,
  inlineDescription,
  requiredLicense,
  edited,
  error,
  hideValidationMessage,
  touched,
  children,
}: FieldShellProps) {
  const FieldLabel = headingClassName ? 'h3' : 'label';
  const showError = touched && error && !hideValidationMessage;
  const accessibilityId = React.useId();
  const descriptionId = description ? `${accessibilityId}-description` : undefined;
  const errorId = showError ? `${accessibilityId}-error` : undefined;
  const describedBy = [descriptionId, errorId].filter(Boolean).join(' ') || undefined;
  const inline =
    inlineDescription &&
    typeof description === 'string' &&
    !!description &&
    !paired &&
    !hideLabel &&
    !labelSuffix &&
    !requiredLicense;
  const descriptionNode =
    typeof description === 'string' ? (
      <p
        id={descriptionId}
        className={cn(descriptionClass, inline && 'order-last basis-full @2xl/form:order-none @2xl/form:basis-auto')}>
        {description}
      </p>
    ) : (
      description && <div id={descriptionId}>{description}</div>
    );

  return (
    <div className="flex flex-col gap-2" data-field-error={error ? true : undefined}>
      {(!hideLabel || labelSuffix || description || requiredLicense) && (
        <div className="min-w-0">
          {(!hideLabel || labelSuffix || requiredLicense) && (
            <div
              className={cn(
                'flex flex-wrap items-center gap-x-2 gap-y-1',
                inline && 'items-baseline gap-y-0 @2xl/form:flex-nowrap',
              )}>
              {!hideLabel && (
                <FieldLabel
                  className={cn(
                    headingClassName ?? 'text-sm font-normal',
                    inline && 'items-baseline @2xl/form:shrink-0',
                  )}>
                  {HeadingIcon && <HeadingIcon aria-hidden="true" className={cn(sectionIconClass, 'self-center')} />}
                  {label}
                  {required && <span className="ml-1 text-destructive">*</span>}
                </FieldLabel>
              )}
              {labelSuffix}
              {requiredLicense && <LicenseFeatureIndicator edition={requiredLicense} />}
              {inline && (
                <>
                  <span aria-hidden="true" className="hidden text-xs text-muted-foreground/60 @2xl/form:inline">
                    ·
                  </span>
                  {descriptionNode}
                </>
              )}
              {!hideLabel && edited && <EditedLabel />}
            </div>
          )}
          {!paired && !inline && descriptionNode}
        </div>
      )}

      <div className="relative">
        <FormFieldAccessibilityContext.Provider
          value={{
            label: ariaLabel ?? label,
            describedBy,
            invalid: Boolean(showError),
          }}>
          {children}
        </FormFieldAccessibilityContext.Provider>
      </div>

      {paired && descriptionNode}
      {showError && (
        <p id={errorId} className="mt-1 text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}

// Memoized wrapper to prevent re-rendering fields when unrelated fields change.
interface SmartFieldProps<T> extends Omit<FieldShellProps, 'children'> {
  render: (value: any, set: FieldChange<T>) => React.ReactNode;
  value: any;
  onChange: FieldChange<T>;
}

function SmartFieldImpl<T>({ render, value, onChange, ...props }: SmartFieldProps<T>) {
  return <FieldShell {...props}>{render(value, onChange)}</FieldShell>;
}

const SmartField = memo(SmartFieldImpl) as typeof SmartFieldImpl;

export const FieldInput = ({
  value,
  autoFocus,
  onChange,
  onKeyDown,
  placeholder,
  type,
  min,
  max,
  step,
  disabled,
  readOnly,
  className,
  'aria-label': ariaLabel,
  ref,
  id,
}: {
  value?: string | number;
  autoFocus?: boolean;
  onChange: (v: any) => void;
  onKeyDown?: (e: React.KeyboardEvent<HTMLInputElement>) => void;
  placeholder?: string;
  type?: string;
  min?: number | string;
  max?: number | string;
  step?: number | string;
  disabled?: boolean;
  readOnly?: boolean;
  className?: string;
  'aria-label'?: string;
  ref?: Ref<HTMLInputElement> | undefined;
  id?: string;
}) => {
  const accessibility = useFormFieldAccessibility();

  return (
    <Input
      disabled={disabled}
      readOnly={readOnly}
      type={type}
      min={min}
      max={max}
      step={step}
      ref={ref}
      // Explicit caller opt-in for a newly opened editor; ordinary fields never steal focus.
      // eslint-disable-next-line jsx-a11y/no-autofocus
      autoFocus={autoFocus}
      value={value ?? ''}
      id={id}
      aria-label={ariaLabel ?? accessibility?.label}
      aria-describedby={accessibility?.describedBy}
      aria-invalid={accessibility?.invalid || undefined}
      onKeyDown={onKeyDown}
      onChange={(e) => {
        const v = e.target.value;
        if (type === 'number') {
          if (v === '') {
            onChange(undefined);
          } else {
            const num = parseFloat(v);
            onChange(isNaN(num) ? v : num);
          }
        } else {
          onChange(v);
        }
      }}
      placeholder={placeholder}
      className={cn('max-w-lg h-(--control-height)', className)}
    />
  );
};

export const FieldTextArea = ({
  value,
  onChange,
  placeholder,
  disabled,
  markdown = false,
}: {
  value?: string;
  onChange: (v: string) => void;
  placeholder?: string;
  type?: string;
  disabled?: boolean;
  markdown?: boolean;
}) => {
  const accessibility = useFormFieldAccessibility();
  const Editor = markdown ? MarkdownDescriptionEditor : Textarea;

  return (
    <Editor
      disabled={disabled}
      value={value ?? ''}
      aria-label={accessibility?.label}
      aria-describedby={accessibility?.describedBy}
      aria-invalid={accessibility?.invalid || undefined}
      onChange={(e) => onChange(e.target.value)}
      placeholder={placeholder}
      className="max-w-full focus-visible:ring-0"
    />
  );
};

export const FieldSwitch = ({
  checked,
  id,
  onChange,
  disabled,
  'aria-label': ariaLabel,
  'aria-describedby': ariaDescribedBy,
}: {
  checked: boolean;
  id: string;
  onChange: (v: boolean) => void;
  disabled?: boolean;
} & Pick<React.ComponentProps<typeof Switch>, 'aria-label' | 'aria-describedby'>) => {
  const accessibility = useFormFieldAccessibility();

  return (
    <div className="flex items-center gap-2">
      <Switch
        checked={checked ?? false}
        id={id}
        aria-label={ariaLabel ?? accessibility?.label}
        aria-describedby={ariaDescribedBy ?? accessibility?.describedBy}
        aria-invalid={accessibility?.invalid || undefined}
        onCheckedChange={onChange}
        disabled={disabled}
      />

      <Label
        htmlFor={id}
        className={cn(
          'min-w-5 text-sm transition-colors font-normal',
          disabled && 'opacity-60',
          checked ? 'text-status-success-foreground' : 'text-muted-foreground',
        )}>
        {checked ? 'On' : 'Off'}
      </Label>
    </div>
  );
};

export const FieldSelect = <TValue extends string>({
  value,
  onChange,
  options,
  disabled,
  placeholder,
  className,
  'aria-label': ariaLabel,
}: {
  value?: TValue | null;
  onChange: (v: TValue) => void;
  options: Array<{
    value: TValue;
    label: React.ReactNode;
    disabled?: boolean;
    requiredLicense?: LicenseEdition;
  }>;
  disabled?: boolean;
  placeholder?: string;
  className?: string;
  'aria-label'?: string;
}) => {
  const accessibility = useFormFieldAccessibility();

  return (
    <Select value={value ?? undefined} onValueChange={(next) => onChange(next as TValue)} disabled={disabled}>
      <SelectTrigger
        aria-label={ariaLabel ?? accessibility?.label}
        aria-describedby={accessibility?.describedBy}
        aria-invalid={accessibility?.invalid || undefined}
        className={cn('w-full max-w-lg', className)}>
        <SelectValue placeholder={placeholder} />
      </SelectTrigger>
      <SelectContent>
        {options.map((option) => (
          <SelectItem key={option.value} value={option.value} disabled={option.disabled}>
            <LicensedFeatureLabel requiredLicense={option.requiredLicense}>{option.label}</LicensedFeatureLabel>
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
};

export const FieldSlider = ({
  value,
  min = 0,
  max = 100,
  step = 1,
  unit = '%',
  disabled,
  onChange,
}: {
  value?: number | null;
  min?: number;
  max?: number;
  step?: number;
  unit?: string;
  disabled?: boolean;
  onChange: (v: number) => void;
}) => {
  const current = typeof value === 'number' ? value : min;
  const accessibility = useFormFieldAccessibility();

  return (
    <div className="flex items-center gap-4 max-w-lg">
      <Slider
        min={min}
        max={max}
        step={step}
        value={[current]}
        onValueChange={([v]) => onChange(v)}
        disabled={disabled}
        aria-label={accessibility?.label}
        aria-describedby={accessibility?.describedBy}
        aria-invalid={accessibility?.invalid || undefined}
        className="flex-1"
      />
      <span className="text-sm text-muted-foreground font-normal tabular-nums w-12 text-right">
        {current}
        {unit}
      </span>
    </div>
  );
};

export function PortMappingField({
  set,
  ports,
  disabled,
}: {
  set: (v: string[]) => void;
  ports: string[];
  disabled?: boolean;
}) {
  return (
    <div className="space-y-2">
      {ports.length === 0 && <span className="text-xs text-muted-foreground">No exposed ports to map.</span>}

      {ports.map((value, idx) => {
        const hasMapping = value.includes(':');
        const [hostPort, containerPort] = hasMapping ? value.split(':') : ['', value];

        return (
          <div key={idx} className="flex w-full max-w-lg">
            <Input
              aria-label={`Host port for ${containerPort}`}
              placeholder="Host port"
              className="min-w-0 h-(--control-height) rounded-r-none!"
              type="number"
              min="0"
              max="65535"
              value={hostPort}
              disabled={disabled}
              onChange={(e) => {
                const newHost = e.target.value;
                const updated = [...ports];

                updated[idx] = newHost ? `${newHost}:${containerPort}` : containerPort;

                set(updated);
              }}
            />

            <span className="flex z-10 items-center justify-center w-20 shadow-xs shrink-0 bg-accent/60 border-r rounded-r-sm border-y border-border text-xs">
              :{containerPort}
            </span>
          </div>
        );
      })}
    </div>
  );
}

type ItemInfo =
  | string
  | {
      label: string;
      description?: string;
      group?: string;
      icon?: React.ComponentType<{ className?: string }>;
      disabled?: boolean;
      requiredLicense?: LicenseEdition;
    };

export function ItemSelector({
  value,
  onChange,
  disabled,
  collection,
  className,
  segmented,
  descriptionPlacement = 'option',
}: {
  value?: string;
  onChange: (v: any) => void;
  disabled?: boolean;
  collection: Record<string, ItemInfo>;
  className?: string;
  segmented?: boolean;
  descriptionPlacement?: 'option' | 'below';
}) {
  const accessibility = useFormFieldAccessibility();
  const descriptionId = React.useId();
  const normalized = Object.fromEntries(
    Object.entries(collection).map(([key, item]) => [key, typeof item === 'string' ? { label: item } : item]),
  );

  const selected = value ? normalized[value] : undefined;
  const showDescriptionBelow = descriptionPlacement === 'below' && Boolean(selected?.description);
  const options = Object.entries(normalized).map(([key, info]) => ({
    value: key,
    label: info.label,
    description: info.description,
    icon: info.icon,
    group: info.group,
    disabled: info.disabled,
    trailing: info.requiredLicense && <LicenseFeatureIndicator edition={info.requiredLicense} />,
    selectedLabel: <LicensedFeatureLabel requiredLicense={info.requiredLicense}>{info.label}</LicensedFeatureLabel>,
  }));
  if (
    segmented &&
    options.length >= 2 &&
    options.length <= 3 &&
    !options.some((option) => option.trailing || option.group)
  ) {
    return <FieldSegmentedControl value={value} options={options} onChange={onChange} disabled={disabled} />;
  }
  return (
    <>
      <DescribedSelect
        value={value}
        onValueChange={onChange}
        options={options}
        placeholder="Select a value..."
        disabled={disabled}
        showDescriptions={descriptionPlacement === 'option'}
        aria-label={accessibility?.label}
        aria-describedby={
          [accessibility?.describedBy, showDescriptionBelow ? descriptionId : undefined].filter(Boolean).join(' ') ||
          undefined
        }
        aria-invalid={accessibility?.invalid || undefined}
        className={cn('w-full max-w-lg', className)}
      />
      {showDescriptionBelow && (
        <p id={descriptionId} className="max-w-lg text-xs leading-relaxed text-muted-foreground">
          {selected?.description}
        </p>
      )}
    </>
  );
}

/* -------------------------------------------------------------------------- */
/*                                 Form logic                                 */
/* -------------------------------------------------------------------------- */

function getValue(obj: any, path: string): any {
  return path.split('.').reduce((acc, key) => acc?.[key], obj);
}

function isObject(item: any): boolean {
  return item && typeof item === 'object' && !Array.isArray(item);
}

function deepMerge<T>(target: any, source: any): T {
  if (!isObject(target) || !isObject(source)) return (source ?? target) as T;

  // A different union variant replaces the object, including its variant-specific fields.
  if (
    (source.$type && target.$type && source.$type !== target.$type) ||
    (typeof source.kind === 'string' && typeof target.kind === 'string' && source.kind !== target.kind)
  ) {
    return source as T;
  }

  const output: any = Array.isArray(target) ? [...target] : { ...target };

  for (const key of Object.keys(source)) {
    const prev = target[key];
    const next = source[key];

    if (isObject(prev) && isObject(next)) {
      output[key] = deepMerge(prev, next);
    } else {
      output[key] = next;
    }
  }

  return output as T;
}

function extractFieldMap<T>(schema: FormSchema<T>): Record<string, FieldConfig<T>> {
  const map: Record<string, FieldConfig<T>> = {};

  for (const sectionKey of Object.keys(schema)) {
    const section = schema[sectionKey];
    for (const item of section.items) {
      if (item.kind === 'field') {
        map[fieldIdentity(item.field)] = item.field;
      } else if (item.kind === 'row') {
        for (const f of item.fields) {
          map[fieldIdentity(f)] = f;
        }
      } else if (item.kind === 'group') {
        for (const sub of item.items) {
          if (sub.kind === 'field') {
            map[fieldIdentity(sub.field)] = sub.field;
          } else if (sub.kind === 'row') {
            for (const f of sub.fields) {
              map[fieldIdentity(f)] = f;
            }
          }
        }
      }
    }
  }

  return map;
}

function computeValidationState<T>(
  original: T,
  merged: T,
  fieldMap: Record<string, FieldConfig<T>>,
): {
  errors: Record<string, string | null>;
  dirty: Record<string, boolean>;
} {
  const errors: Record<string, string | null> = {};
  const dirty: Record<string, boolean> = {};

  for (const [identity, field] of Object.entries(fieldMap)) {
    const key = field.key as string;
    const dirtyKey = fieldDirtyKey(field);
    const val = getValue(merged, key);
    const currentDirtyVal = getValue(merged, dirtyKey) ?? field.dirtyDefault;
    const originalDirtyVal = getValue(original, dirtyKey) ?? field.dirtyDefault;

    dirty[identity] = !areValuesEqual(currentDirtyVal, originalDirtyVal);

    const isEmpty = val === undefined || val === '';
    let err: string | null = null;

    if (field.required && isEmpty) {
      err = 'Required';
    } else if (field.validate) {
      err = field.validate(val);
    }

    errors[identity] = err;
  }

  return { errors, dirty };
}

const matchingGroupField = <T,>({ items, label, title, description }: GroupFieldConfig<T>) => {
  const [first] = items;
  if (first?.kind !== 'field' || title || description) return undefined;
  return first.field.label === label ? first.field : undefined;
};

const fieldIdentity = <T,>(field: FieldConfig<T>) => field.id ?? (field.key as string);
const fieldDirtyKey = <T,>(field: FieldConfig<T>) => field.dirtyKey ?? (field.key as string);

function buildNavigationSections<T>(
  schema: FormSchema<T>,
  dirty: Record<string, boolean>,
  errors: Record<string, string | null>,
  touched: Record<string, boolean>,
  mode: 'add' | 'edit',
): FormNavigationSection[] {
  const fieldState = (field: FieldConfig<T>) => {
    const identity = fieldIdentity(field);
    const key = field.key as string;

    return {
      dirty: mode === 'edit' && !!dirty[identity],
      error: (!!touched[identity] || !!touched[key]) && !!errors[identity],
    };
  };

  const rowState = (fields: FieldConfig<T>[]) =>
    fields.reduce(
      (state, field) => {
        const next = fieldState(field);
        return {
          dirty: state.dirty || next.dirty,
          error: state.error || next.error,
        };
      },
      { dirty: false, error: false },
    );

  const groupState = (group: GroupFieldConfig<T>) =>
    group.items.reduce(
      (state, item) => {
        const next = item.kind === 'field' ? fieldState(item.field) : rowState(item.fields);
        return {
          dirty: state.dirty || next.dirty,
          error: state.error || next.error,
        };
      },
      { dirty: false, error: false },
    );

  return Object.entries(schema).map(([sectionKey, section]) => ({
    key: sectionKey,
    title: section.title?.trim() || sectionKey.charAt(0).toUpperCase() + sectionKey.slice(1),
    items: section.items.map((item): FormNavigationItem => {
      if (item.kind === 'field') {
        const identity = fieldIdentity(item.field);
        return {
          id: identity,
          label: item.field.label,
          navigation: item.field.navigation,
          ...fieldState(item.field),
        };
      }

      if (item.kind === 'row') {
        return {
          id: item.id,
          label:
            item.fields
              .map((field) => field.label.trim())
              .filter(Boolean)
              .join(' / ') || item.id,
          ...rowState(item.fields),
        };
      }

      return {
        id: item.id,
        label: item.label,
        navigation: item.navigation,
        ...groupState(item),
      };
    }),
  }));
}

const FormNavigationSelectItem = ({ item }: { item: FormNavigationItem }) => (
  <SelectItem
    value={item.id}
    className={cn('text-xs font-normal text-foreground/90', item.error && 'text-destructive focus:text-destructive')}>
    <FormNavigationIcon item={item} />
    {(item.dirty || item.error) && (
      <span className={cn('size-1.5 shrink-0 rounded-full', item.error ? 'bg-destructive' : 'bg-primary')} />
    )}
    <span className="min-w-0 flex-1 truncate font-normal">{item.label}</span>
    {item.error ? (
      <span className="text-3xs text-destructive">Needs attention</span>
    ) : (
      item.dirty && <span className="text-3xs text-primary">Edited</span>
    )}
  </SelectItem>
);

/* ------------------------------ Draft helpers ----------------------------- */

type DraftStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

function loadDraft<T>(key: string, expectedVersion?: string | number, storage?: DraftStorage): StoredDraft<T> | null {
  try {
    const raw = (storage ?? localStorage).getItem(key);
    if (!raw) return null;

    const parsed = JSON.parse(raw) as StoredDraft<T>;
    if (!parsed || typeof parsed !== 'object') return null;

    if (expectedVersion !== undefined && parsed.version !== expectedVersion) {
      clearDraft(key, storage);
      toast.info('An older browser draft was discarded because the saved fields changed.');
      return null;
    }

    if (!parsed.update || typeof parsed.update !== 'object') return null;

    return parsed;
  } catch {
    return null;
  }
}

function persistDraft<T>(
  key: string,
  version: string | number | undefined,
  update: Partial<T>,
  storage?: DraftStorage,
  savedAt = new Date().toISOString(),
): StoredDraft<T> | undefined {
  try {
    const payload: StoredDraft<T> = {
      version,
      update,
      savedAt,
    };
    (storage ?? localStorage).setItem(key, JSON.stringify(payload));
    return payload;
  } catch {
    return undefined;
  }
}

function clearDraft(key: string, storage?: DraftStorage) {
  try {
    (storage ?? localStorage).removeItem(key);
  } catch {
    // ignore
  }
}

/* -------------------------------------------------------------------------- */
/*                                 FormShell                                  */
/* -------------------------------------------------------------------------- */

export const formEditorClass = 'my-0 overflow-hidden rounded-md border md:mx-0';

const sectionHeadingClass = 'flex items-center text-md font-medium leading-5';
const itemClass = 'group/form-section relative min-w-0 scroll-mt-22 pt-6 pb-4 first:pt-0 last:pb-0 xl:scroll-mt-20';

function highlightSection(target: HTMLElement) {
  target.animate?.([{ offset: 0.2, backgroundColor: 'color-mix(in srgb, var(--primary) 6%, transparent)' }], {
    duration: 1100,
  });
}

function focusError(field: HTMLElement) {
  field.scrollIntoView?.({ block: 'center' });
  // A compound field may have a mode picker or file input before its editor.
  const target = field.querySelector<HTMLElement>('[data-field-error-target]') ?? field;
  target
    .querySelector<HTMLElement>(
      'input:enabled:not([type="hidden"]), textarea:enabled, select:enabled, [role="textbox"], [role="combobox"]:enabled, [role="radio"]:enabled, [role="switch"]:enabled',
    )
    ?.focus({ preventScroll: true });
}

export function FormShell<T>({
  title,
  schema,
  original,
  update,
  setUpdate,
  onSave,
  disabled: readOnly,
  mode = 'edit',
  pending = false,
  draftKey: unscopedDraftKey,
  draftVersion: schemaVersion,
  draftStorage,
  onReset,
  pendingChanges = false,
  normalizeUpdate,
  prepareDraft,
  preparePreview,
  renderPreview,
  saveLabel,
  saveDisabled = false,
  saveDisabledReason,
  showValidationLink = false,
  confirmSave,
}: {
  title?: string;
  schema: FormSchema<T>;
  original: T;
  update: Partial<T>;
  setUpdate: React.Dispatch<React.SetStateAction<Partial<T>>>;
  /** Pass null when every section has independent actions and there is no form-wide save. */
  onSave: ((payload: T) => Promise<void>) | null;
  disabled?: boolean;
  mode?: 'add' | 'edit';
  pending?: boolean;
  draftKey?: string;
  draftVersion?: string | number;
  draftStorage?: DraftStorage;
  onReset?: () => void | false;
  pendingChanges?: boolean;
  /** Remove reverted edits before updating form state or persisting a browser draft. */
  normalizeUpdate?: (update: Partial<T>) => Partial<T>;
  /** Select draftable settings before applying shared secret exclusions on save and restore. */
  prepareDraft?: (value: Partial<T>) => Partial<T>;
  /** Remove editor-only metadata before masking and displaying changes. */
  preparePreview?: (value: T) => unknown;
  /** Include private editor diffs without putting their contents into the form or its persisted draft. */
  renderPreview?: (settings: React.ReactNode) => React.ReactNode;
  saveLabel?: string;
  saveDisabled?: boolean;
  saveDisabledReason?: string;
  showValidationLink?: boolean;
  confirmSave?: (payload: T) => Promise<boolean>;
}) {
  const resourceAction = React.useContext(ResourceFormActionContext);
  const actionLabel = saveLabel ?? (resourceAction?.mode === mode ? resourceAction.label : 'Save');
  const draftKey = useFormDraftKey(unscopedDraftKey);
  const disabled = readOnly || pending;

  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [previewOpen, setPreviewOpen] = useState(false);
  const [optimisticOriginal, setOptimisticOriginal] = useState<T | null>(null);

  const [draft, setDraft] = useState<StoredDraft<T>>();
  const [draftFailed, setDraftFailed] = useState(false);
  const [draftLoadedBanner, setDraftLoadedBanner] = useState(false);

  const sections = Object.keys(schema);

  const fieldMap = useMemo(() => extractFieldMap(schema), [schema]);
  const excludedDraftPaths = JSON.stringify(
    Object.values(fieldMap)
      .filter((field) => field.persistDraft === false)
      .map((field) => field.key),
  );
  const safeDraft = useCallback(
    (value: Partial<T>) =>
      sanitizeDraft(prepareDraft ? prepareDraft(value) : value, JSON.parse(excludedDraftPaths) as string[]),
    [excludedDraftPaths, prepareDraft],
  );
  // Compare only persisted fields: no credentials enter the draft or its version.
  const draftVersion = JSON.stringify([schemaVersion, safeDraft(original as Partial<T>)]);
  const lastDraftKey = useRef(draftKey);
  const effectiveOriginal = useMemo(() => optimisticOriginal ?? original, [optimisticOriginal, original]);
  const merged = useMemo(() => deepMerge<T>(effectiveOriginal, update), [effectiveOriginal, update]);

  const { errors, dirty } = useMemo(
    () => computeValidationState(effectiveOriginal, merged, fieldMap),
    [effectiveOriginal, merged, fieldMap],
  );
  const navigationSections = useMemo(
    () => buildNavigationSections(schema, dirty, errors, touched, mode),
    [schema, dirty, errors, touched, mode],
  );
  const formRef = useRef<HTMLDivElement>(null);
  const [sectionPickerOpen, setSectionPickerOpen] = useState(false);
  const pendingMobileSection = useRef<string | null>(null);
  const pendingJump = useRef<{ target: HTMLElement; highlightOnArrival: boolean } | null>(null);
  const [selectedNavigationId, setSelectedNavigationId] = useState<string | undefined>(
    () => new URLSearchParams(window.location.search).get('section') || window.location.hash.slice(1) || undefined,
  );
  const selectedNavigationValue = useMemo(
    () =>
      selectedNavigationId &&
      navigationSections.some((section) => section.items.some((item) => item.id === selectedNavigationId))
        ? selectedNavigationId
        : navigationSections[0]?.items[0]?.id,
    [navigationSections, selectedNavigationId],
  );

  // Reconnect only when sections change, not on each field edit.
  const navigationTargetKey = JSON.stringify(
    navigationSections.flatMap((section) => section.items.map((item) => item.id)),
  );
  useEffect(() => {
    const ids: string[] = JSON.parse(navigationTargetKey);
    const targets = ids
      .map((id) => document.getElementById(id))
      .filter((element): element is HTMLElement => !!element && !!formRef.current?.contains(element));
    const scrollRoot = formRef.current?.closest<HTMLElement>('#main-scroll-container') ?? null;
    const scrollElement = scrollRoot ?? document.scrollingElement;
    const scrollTarget = scrollRoot ?? window;
    const visible = new Set<Element>();
    let atBottom = false;
    let frame: number | undefined;
    const updateCurrent = () => {
      // The final section may never reach the top of the viewport.
      atBottom =
        !!scrollElement &&
        scrollElement.scrollTop > 0 &&
        scrollElement.scrollHeight - scrollElement.scrollTop - scrollElement.clientHeight <= 2;
      // During a smooth jump the sidebar should move directly to the chosen
      // link, without selecting every section the viewport passes on the way.
      if (pendingJump.current) return;
      // Reflow can reveal the end of the form while a control is still in use.
      const focused = document.activeElement?.closest<HTMLElement>('[data-form-section-current]');
      const current =
        focused && visible.has(focused)
          ? focused
          : atBottom
            ? targets.at(-1)
            : targets.find((target) => visible.has(target));
      if (current) setSelectedNavigationId(current.id);
    };
    const onScroll = () => {
      if (frame !== undefined) return;
      frame = requestAnimationFrame(() => {
        frame = undefined;
        const reachedBottom =
          !!scrollElement &&
          scrollElement.scrollTop > 0 &&
          scrollElement.scrollHeight - scrollElement.scrollTop - scrollElement.clientHeight <= 2;
        if (reachedBottom !== atBottom) updateCurrent();
      });
    };
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) visible.add(entry.target);
          else visible.delete(entry.target);
        }
        updateCurrent();
      },
      { root: scrollRoot, rootMargin: '-112px 0px 0px 0px', threshold: 0 },
    );
    const onScrollEnd = () => {
      const jump = pendingJump.current;
      if (!jump) return;
      pendingJump.current = null;
      if (!visible.has(jump.target)) updateCurrent();
      else if (jump.highlightOnArrival) highlightSection(jump.target);
    };
    targets.forEach((target) => observer.observe(target));
    scrollTarget.addEventListener('scrollend', onScrollEnd);
    scrollTarget.addEventListener('scroll', onScroll, { passive: true });
    return () => {
      observer.disconnect();
      pendingJump.current = null;
      scrollTarget.removeEventListener('scrollend', onScrollEnd);
      scrollTarget.removeEventListener('scroll', onScroll);
      if (frame !== undefined) cancelAnimationFrame(frame);
    };
  }, [navigationTargetKey]);

  useEffect(() => {
    const section = new URLSearchParams(window.location.search).get('section');
    if (!section) return;
    const frame = requestAnimationFrame(() => {
      const target = document.getElementById(section);
      if (target && formRef.current?.contains(target)) target.scrollIntoView?.({ block: 'start' });
    });
    return () => cancelAnimationFrame(frame);
  }, [navigationTargetKey]);

  const settingsChanged = !areValuesEqual(effectiveOriginal, merged);
  const hasChanges = pendingChanges || settingsChanged;
  if (previewOpen && !hasChanges) setPreviewOpen(false);
  const isValid = useMemo(() => Object.values(errors).every((v) => !v), [errors]);
  const canSave = hasChanges && !disabled && !saveDisabled && !saveDisabledReason && isValid;
  function saveControl(button: React.ReactElement) {
    if (saveDisabledReason === undefined) return button;
    return (
      <Tooltip>
        <TooltipTrigger asChild>
          <span
            tabIndex={saveDisabledReason ? 0 : undefined}
            role={saveDisabledReason ? 'group' : undefined}
            aria-label={saveDisabledReason ? actionLabel + ' unavailable' : undefined}
            className="inline-flex rounded-md focus-visible:ring-2 focus-visible:ring-ring">
            {button}
          </span>
        </TooltipTrigger>
        {saveDisabledReason && <TooltipContent>{saveDisabledReason}</TooltipContent>}
      </Tooltip>
    );
  }
  const lastSavedAtLabel = draft?.savedAt ? fromNow(draft.savedAt as any) : undefined;

  const previousOriginalRef = useRef(original);

  useEffect(() => {
    if (!optimisticOriginal) {
      previousOriginalRef.current = original;
      return;
    }

    const originalCaughtUp = areValuesEqual(original, optimisticOriginal);
    const originalChanged = !areValuesEqual(previousOriginalRef.current, original);

    if (originalCaughtUp || originalChanged) {
      setOptimisticOriginal(null);
    }

    previousOriginalRef.current = original;
  }, [original, optimisticOriginal]);

  const restoreDraft = React.useEffectEvent((stored: Partial<T>) => {
    const restored = safeDraft(stored);
    return normalizeUpdate ? normalizeUpdate(restored) : restored;
  });

  /* ------------------------- Load draft on first mount ------------------------- */
  useEffect(() => {
    if (lastDraftKey.current !== draftKey) {
      setUpdate({});
      setOptimisticOriginal(null);
      setTouched({});
      setPreviewOpen(false);
      setDraft(undefined);
      setDraftLoadedBanner(false);
      setDraftFailed(false);
      lastDraftKey.current = draftKey;
    }
    if (!draftKey) return;
    const stored = loadDraft<T>(draftKey, draftVersion, draftStorage);
    if (!stored || !stored.update) return;

    const restored = restoreDraft(stored.update);
    if (!Object.keys(restored).length) {
      clearDraft(draftKey, draftStorage);
      return;
    }
    const restoredDraft = persistDraft<T>(draftKey, draftVersion, restored, draftStorage, stored.savedAt);
    setUpdate((prev) => deepMerge<Partial<T>>(prev ?? {}, restored));
    // Synchronize the form banner with the draft restored from external storage.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setDraft(restoredDraft ?? stored);
    setDraftLoadedBanner(true);
  }, [draftKey, draftVersion, draftStorage, setUpdate, excludedDraftPaths]);

  useDraftUnloadWarning(draftFailed);

  /* ----------------------------- Field change API ----------------------------- */
  const handleChange = useCallback(
    (key: string, partialOrUpdater: Partial<T> | ((prev: Partial<T>) => Partial<T>)) => {
      if (disabled) return;

      setTouched((prev) => {
        if (prev[key]) return prev;
        return { ...prev, [key]: true };
      });

      const current = update ?? {};
      const resolved = typeof partialOrUpdater === 'function' ? partialOrUpdater(current) : partialOrUpdater;
      const patch = deepMerge<Partial<T>>(current, resolved);
      const next = normalizeUpdate ? normalizeUpdate(patch) : patch;

      setUpdate(next);

      if (draftKey && typeof window !== 'undefined') {
        const safeUpdate = safeDraft(next);
        if (!Object.keys(safeUpdate).length) {
          clearDraft(draftKey, draftStorage);
          setDraftFailed(false);
          setDraft(undefined);
          setDraftLoadedBanner(false);
          return;
        }
        const saved = persistDraft<T>(draftKey, draftVersion, safeUpdate, draftStorage);
        setDraftFailed(!saved);
        if (saved) setDraft(saved);
      }
    },
    [disabled, update, setUpdate, draftKey, draftVersion, draftStorage, safeDraft, normalizeUpdate],
  );

  const fieldHandlers = useMemo(
    () =>
      new Map<string, FieldChange<T>>(
        Object.values(fieldMap).map((field) => [
          field.key,
          ((partialOrUpdater) => {
            handleChange(field.key, partialOrUpdater);
          }) as FieldChange<T>,
        ]),
      ),
    [fieldMap, handleChange],
  );
  const getFieldHandler = (key: string) => fieldHandlers.get(key)!;

  const reset = useCallback(() => {
    if (onReset) {
      if (onReset() === false) return;
    } else {
      setUpdate({});
    }
    setOptimisticOriginal(null);
    setDraftFailed(false);
    setTouched({});
    if (draftKey && typeof window !== 'undefined') {
      clearDraft(draftKey, draftStorage);
      setDraft(undefined);
      setDraftLoadedBanner(false);
    }
  }, [onReset, setUpdate, draftKey, draftStorage]);

  const handleNavigationSelect = useCallback((id: string, error = false) => {
    const target = document.getElementById(id);
    if (!target || !formRef.current?.contains(target)) return;
    setSelectedNavigationId(id);
    window.history.replaceState(window.history.state, '', `${window.location.pathname}${window.location.search}#${id}`);
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    const field = error ? target.querySelector<HTMLElement>('[data-field-error]') : null;
    pendingJump.current = null;
    if (!reduced) {
      const root = target.closest<HTMLElement>('#main-scroll-container');
      const scroller = root ?? document.scrollingElement;
      const top = target.getBoundingClientRect().top;
      const offscreen = top < 0 || top >= window.innerHeight;
      // An already aligned or boundary-clamped section won't fire scrollend.
      const offset =
        top - (root?.getBoundingClientRect().top ?? 0) - (parseFloat(getComputedStyle(target).scrollMarginTop) || 0);
      const canMove =
        scroller &&
        (offset < -1
          ? scroller.scrollTop > 0
          : offset > 1 && scroller.scrollHeight - scroller.clientHeight - scroller.scrollTop > 1);
      if (!field && 'onscrollend' in (root ?? window) && (offscreen || canMove)) {
        pendingJump.current = { target, highlightOnArrival: offscreen };
      }
      if (!pendingJump.current?.highlightOnArrival) highlightSection(target);
    }
    if (field) focusError(field);
    else target.scrollIntoView?.({ block: 'start', behavior: reduced ? 'auto' : 'smooth' });
    return field?.contains(document.activeElement);
  }, []);

  function selectMobileSection(id: string) {
    const error = navigationSections.some((section) => section.items.some((item) => item.id === id && item.error));
    return handleNavigationSelect(id, error);
  }

  const validateAll = useCallback(
    (value: T) => {
      const { errors: allErrors } = computeValidationState(effectiveOriginal, value, fieldMap);
      const valid = Object.values(allErrors).every((v) => !v);

      // mark all fields as touched so errors become visible
      setTouched((prev) => {
        const next: Record<string, boolean> = { ...prev };
        for (const [identity, field] of Object.entries(fieldMap)) {
          next[identity] = true;
          next[field.key as string] = true;
        }
        return next;
      });

      return valid;
    },
    [effectiveOriginal, fieldMap],
  );

  const confirm = useCallback(async () => {
    if (!onSave) return;
    const valid = validateAll(merged);
    if (!valid) return;

    try {
      if (confirmSave && !(await confirmSave(merged as T))) return;

      const savedValue = merged as T;
      await onSave(savedValue);
      if (draftKey && draft && areValuesEqual(draft, loadDraft<T>(draftKey, undefined, draftStorage))) {
        clearDraft(draftKey, draftStorage);
      }
      if (lastDraftKey.current !== draftKey) return;
      setDraftFailed(false);
      setOptimisticOriginal(savedValue);
      setUpdate({});
      setTouched({});

      if (draftKey && typeof window !== 'undefined') {
        setDraft(undefined);
        setDraftLoadedBanner(false);
      }
    } catch (error) {
      notifyRequestError(error);
    }
  }, [validateAll, merged, confirmSave, onSave, draftKey, draft, draftStorage, setUpdate]);

  /* -------------------------------------------------------------------------- */
  /*                                    UI                                     */
  /* -------------------------------------------------------------------------- */

  const compactSave =
    onSave &&
    saveControl(
      <Button size="sm" onClick={confirm} disabled={!canSave} aria-description={saveDisabledReason || undefined}>
        {pending ? <Loader2 className="size-4 animate-spin" /> : mode === 'edit' && <Save className="size-3.5" />}
        {actionLabel}
      </Button>,
    );
  const previewOriginal = previewOpen && preparePreview ? preparePreview(effectiveOriginal) : effectiveOriginal;
  const previewModified = previewOpen && preparePreview ? preparePreview(merged) : merged;
  const settingsPreview = previewOpen && (!renderPreview || !areValuesEqual(previewOriginal, previewModified)) && (
    <MonacoDiff
      original={maskFormSecrets(previewOriginal, JSON.parse(excludedDraftPaths))}
      modified={maskFormSecrets(previewModified, JSON.parse(excludedDraftPaths))}
      format="yaml"
    />
  );
  const reviewErrors = showValidationLink && hasChanges && !disabled && !isValid && (
    <button
      type="button"
      className="inline-flex items-center gap-1.5 self-center text-xs text-destructive max-sm:min-h-9 hover:underline"
      onClick={() => {
        validateAll(merged);
        const field = formRef.current?.querySelector<HTMLElement>('[data-field-error]');
        if (field) focusError(field);
      }}>
      <CircleAlert className="size-3.5" /> Review errors
    </button>
  );

  const groupedSections = mode === 'edit';

  const isDisabled = (field: FieldConfig<T>) => !!field.disabled || (!!disabled && !field.ignoreFormDisabled);

  function renderField(
    field: FieldConfig<T>,
    className: string,
    {
      standalone = false,
      hideLabel = false,
      paired = false,
      sectionHeading = false,
      headingIcon = field.navigation?.icon,
    } = {},
  ) {
    const key = field.key as string;
    const identity = fieldIdentity(field);
    const fieldDisabled = isDisabled(field);
    return (
      <fieldset
        id={standalone ? identity : undefined}
        data-form-section-current={standalone ? selectedNavigationValue === identity : undefined}
        key={identity}
        disabled={fieldDisabled}
        className={cn(className, fieldDisabled && 'pointer-events-none')}>
        <SmartField
          render={field.render}
          value={getValue(merged, key)}
          onChange={getFieldHandler(key)}
          label={field.label}
          ariaLabel={field.ariaLabel}
          labelSuffix={field.labelSuffix}
          hideLabel={hideLabel}
          headingClassName={standalone || sectionHeading ? sectionHeadingClass : undefined}
          headingIcon={standalone || sectionHeading ? headingIcon : undefined}
          paired={paired}
          required={field.required && !fieldDisabled}
          description={field.description}
          inlineDescription={field.inlineDescription}
          requiredLicense={field.requiredLicense}
          edited={mode === 'edit' && !!dirty[identity]}
          error={errors[identity]}
          hideValidationMessage={field.hideValidationMessage}
          touched={!!touched[identity] || !!touched[key]}
        />
      </fieldset>
    );
  }

  function renderRow(row: RowFieldConfig<T>) {
    return (
      <FormFieldRow columns={row.columns} gap={row.gap} className={row.className}>
        {row.fields.map((field) => renderField(field, 'relative min-w-0', { paired: true }))}
      </FormFieldRow>
    );
  }

  const form = (
    <div
      ref={formRef}
      className={cn('flex min-w-0 flex-col', groupedSections ? 'w-full gap-(--section-gap)' : 'gap-6 xl:grow')}>
      {draftFailed && (
        <p role="alert" className="text-sm text-status-warning-foreground">
          This browser could not store your latest changes. Save before reloading.
        </p>
      )}
      {/* Draft banner (if we restored a draft) */}
      {draftLoadedBanner && (
        <div className="rounded-md border border-dashed border-primary/40 bg-primary/5 px-3 py-2 text-xs text-muted-foreground flex flex-wrap items-center justify-between gap-3">
          <div className="flex flex-wrap gap-0.5">
            <span>Restored your settings from this browser. Re-enter any missing credentials.</span>
            {lastSavedAtLabel && <span>(updated {lastSavedAtLabel}).</span>}
          </div>
          <div className="flex items-center gap-1">
            <Button type="button" variant="ghost" className="h-6 px-2 text-xs" onClick={reset} disabled={disabled}>
              Discard draft
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="icon"
              aria-label="Dismiss"
              className="h-6 w-6 text-muted-foreground"
              onClick={() => setDraftLoadedBanner(false)}>
              <X className="w-3 h-3" />
            </Button>
          </div>
        </div>
      )}

      <div className={cn('xl:hidden', !groupedSections && 'sticky top-0 z-20 rounded-lg border bg-sidebar p-3')}>
        <div className="flex items-center justify-end">
          <Select
            value={selectedNavigationValue}
            onOpenChange={setSectionPickerOpen}
            onValueChange={(id) => {
              // Keyboard typeahead can change the section without opening the picker.
              if (sectionPickerOpen) pendingMobileSection.current = id;
              else selectMobileSection(id);
            }}>
            <SelectTrigger aria-label="Jump to section" className="min-h-(--control-height) w-full text-sm shadow-none">
              <SelectValue placeholder="Jump to section" />
            </SelectTrigger>
            <SelectContent
              className="max-h-80"
              onCloseAutoFocus={(event) => {
                // Wait for the picker's focus trap to release before focusing an invalid field.
                const id = pendingMobileSection.current;
                pendingMobileSection.current = null;
                if (id && selectMobileSection(id)) event.preventDefault();
              }}>
              {navigationSections.map((section, sectionIndex) => (
                <React.Fragment key={section.key}>
                  {sectionIndex > 0 && <SelectSeparator />}
                  <SelectGroup>
                    {section.title ? (
                      <SelectLabel className="text-3xs uppercase text-muted-foreground">{section.title}</SelectLabel>
                    ) : (
                      sectionIndex === 0 &&
                      title && <SelectLabel className="text-3xs uppercase text-muted-foreground">{title}</SelectLabel>
                    )}
                    {section.items.map((item) => (
                      <FormNavigationSelectItem key={`${section.key}:${item.id}`} item={item} />
                    ))}
                  </SelectGroup>
                </React.Fragment>
              ))}
            </SelectContent>
          </Select>
        </div>
      </div>

      <div className="flex min-w-0 items-start gap-(--section-gap) xl:grow">
        <main
          inert={pending}
          data-section-layout="divided"
          onFocusCapture={(event) => {
            const section = event.target.closest<HTMLElement>('[data-form-section-current]');
            if (section?.id && event.currentTarget.contains(section)) setSelectedNavigationId(section.id);
          }}
          className="resource-form-surface surface-form-controls @container/form flex min-w-0 flex-1 flex-col gap-8">
          {sections.map((sectionKey) => {
            const section = schema[sectionKey];

            return (
              <div key={sectionKey} className="flex min-w-0 flex-col divide-y divide-border/50">
                {section.title && (
                  <h2 className="flex items-center gap-3 border-none text-xs font-medium uppercase tracking-wide text-muted-foreground after:h-px after:flex-1 after:bg-border">
                    {section.title}
                  </h2>
                )}

                {section.items.map((item) => {
                  if (item.kind === 'field') {
                    return renderField(item.field, itemClass, { standalone: true });
                  }

                  if (item.kind === 'row') {
                    return (
                      <section
                        id={item.id}
                        key={item.id}
                        className={itemClass}
                        data-form-section-current={selectedNavigationValue === item.id}>
                        {renderRow(item)}
                      </section>
                    );
                  }

                  // Group
                  const group = item;
                  const GroupIcon = group.navigation?.icon;
                  const matching = matchingGroupField(group);
                  const sole = group.items.length === 1 ? matching : undefined;
                  const soleDisabled = sole && isDisabled(sole);
                  // Keep the same heading when a selection reveals additional fields.
                  const headingField = !group.requiredLicense ? matching : undefined;
                  return (
                    <section
                      id={group.id}
                      key={group.id}
                      data-form-section-current={selectedNavigationValue === group.id}
                      className={cn(itemClass, group.direction === 'horizontal' ? 'flex-row' : 'flex-col')}>
                      <div className={cn('flex w-full flex-col', sole ? 'gap-2' : 'gap-4')}>
                        {!headingField &&
                          (group.title || group.label || group.description || group.requiredLicense) && (
                            <div className="flex items-start justify-between gap-3">
                              <div className="flex min-w-0 flex-1 flex-col">
                                {(group.title || group.label) && (
                                  <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                                    <h3 className={sectionHeadingClass}>
                                      {GroupIcon && <GroupIcon aria-hidden="true" className={sectionIconClass} />}
                                      {group.title || group.label}
                                      {sole?.required && !soleDisabled && (
                                        <span className="ml-1 text-destructive">*</span>
                                      )}
                                    </h3>
                                    {sole && mode === 'edit' && dirty[fieldIdentity(sole)] && <EditedLabel />}
                                  </div>
                                )}
                                {typeof group.description === 'string' ? (
                                  <p className={descriptionClass}>{group.description}</p>
                                ) : (
                                  group.description
                                )}
                              </div>
                              {group.requiredLicense && (
                                <LicenseFeatureIndicator edition={group.requiredLicense} className="mt-0.5" />
                              )}
                            </div>
                          )}
                        {group.items.map((sub) => {
                          if (sub.kind === 'field') {
                            return renderField(
                              sub.field,
                              cn('relative min-w-0', group.direction === 'horizontal' && 'flex-1'),
                              {
                                hideLabel: sub.field === sole && !headingField,
                                sectionHeading: sub.field === headingField,
                                headingIcon: group.navigation?.icon,
                              },
                            );
                          }

                          const row = sub;
                          return (
                            <div
                              key={row.id}
                              id={row.id}
                              className={`w-full ${group.direction === 'horizontal' ? 'flex-1' : ''} rounded-md scroll-mt-22 xl:scroll-mt-20`}>
                              {renderRow(row)}
                            </div>
                          );
                        })}
                      </div>
                    </section>
                  );
                })}
              </div>
            );
          })}
        </main>

        <FormSidebar
          title={title}
          sections={navigationSections}
          current={selectedNavigationValue}
          onSelect={handleNavigationSelect}
          edit={groupedSections}>
          {onSave && (mode === 'add' || hasChanges) && (
            <>
              {reviewErrors}
              {saveControl(
                <Button
                  className="h-auto min-h-(--control-height) w-full gap-1.5 px-2 py-1.5 leading-tight whitespace-normal"
                  disabled={!canSave}
                  aria-description={saveDisabledReason || undefined}
                  onClick={confirm}>
                  {pending ? (
                    <Loader2 className="size-4 animate-spin" />
                  ) : mode === 'edit' ? (
                    <Save className="size-3.5" />
                  ) : (
                    !saveLabel && resourceAction?.mode === 'add' && <Plus aria-hidden className="size-3.5" />
                  )}
                  {actionLabel}
                </Button>,
              )}
              {mode === 'edit' && (
                <div className="grid grid-cols-2 gap-2">
                  <Button size="sm" variant="outline" aria-label="Preview Changes" onClick={() => setPreviewOpen(true)}>
                    <Eye className="size-3.5 text-muted-foreground" />
                    Preview
                  </Button>
                  <Button size="sm" variant="outline" onClick={reset} disabled={disabled}>
                    <RotateCcw className="size-3.5 text-muted-foreground" />
                    Reset
                  </Button>
                </div>
              )}
            </>
          )}
        </FormSidebar>
      </div>

      {/* Bottom action bar for small screens */}
      {onSave && (
        <div className="sticky bottom-0 z-20 rounded-lg border bg-sidebar p-3 max-sm:p-2 max-sm:pb-[max(0.5rem,env(safe-area-inset-bottom))] xl:hidden">
          <div className="flex flex-wrap justify-end gap-2">
            {mode === 'edit' && (
              <>
                <Button variant="outline" size="sm" onClick={reset} disabled={disabled || !hasChanges}>
                  <RotateCcw className="size-4" />
                  <span className="max-sm:sr-only">Reset</span>
                </Button>

                <Button variant="outline" size="sm" disabled={!hasChanges} onClick={() => setPreviewOpen(true)}>
                  <Eye className="size-4" /> <span className="max-sm:sr-only">Preview Changes</span>
                </Button>
              </>
            )}
            {reviewErrors}
            {compactSave}
          </div>
        </div>
      )}

      {/* Preview Modal */}
      <Dialog open={previewOpen} onOpenChange={setPreviewOpen}>
        <DialogContent
          aria-describedby={undefined}
          onOpenAutoFocus={(e) => {
            e.preventDefault();
          }}
          className="w-full max-w-275 sm:max-w-275">
          <DialogHeader>
            <DialogTitle icon={Eye}>Configuration changes</DialogTitle>
          </DialogHeader>

          {renderPreview ? renderPreview(settingsPreview || null) : settingsPreview}
        </DialogContent>
      </Dialog>
    </div>
  );
  return <FormSaveControl.Provider value={compactSave}>{form}</FormSaveControl.Provider>;
}
export function areValuesEqual(a: any, b: any): boolean {
  if (a === b) return true;
  const isEmptyA =
    a === undefined ||
    a === null ||
    (typeof a === 'string' && a.trim().length === 0) ||
    (Array.isArray(a) && a.length === 0) ||
    (isObject(a) && Object.keys(a).length === 0);
  const isEmptyB =
    b === undefined ||
    b === null ||
    (typeof b === 'string' && b.trim().length === 0) ||
    (Array.isArray(b) && b.length === 0) ||
    (isObject(b) && Object.keys(b).length === 0);
  if (isEmptyA && isEmptyB) return true;

  try {
    return JSON.stringify(a) === JSON.stringify(b);
  } catch {
    return false;
  }
}
