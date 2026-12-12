import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';

export type RuntimeTargetOption = {
  value: string;
  label: string;
  disabled?: boolean;
};

export const RuntimeTargetSelect = ({
  value,
  options,
  placeholder,
  ariaLabel,
  onValueChange,
}: {
  value?: string;
  options: RuntimeTargetOption[];
  placeholder: string;
  ariaLabel: string;
  onValueChange: (value: string) => void;
}) => (
  <Select value={value} onValueChange={onValueChange}>
    <SelectTrigger aria-label={ariaLabel} className="h-8 min-w-0 max-w-full text-xs shadow-none sm:max-w-72">
      <SelectValue placeholder={placeholder} />
    </SelectTrigger>
    <SelectContent>
      <SelectGroup>
        {options.map((option) => (
          <SelectItem key={option.value} value={option.value} disabled={option.disabled}>
            <span className="truncate">{option.label}</span>
          </SelectItem>
        ))}
      </SelectGroup>
    </SelectContent>
  </Select>
);
