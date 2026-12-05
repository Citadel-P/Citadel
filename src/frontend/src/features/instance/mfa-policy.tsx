import { useId } from 'react';
import { MfaPolicy } from '@/api/generated/api.types';
import { DescribedSelect } from '@/components/custom/described-select';
import { mfaPolicyDescription, mfaPolicyOptions } from '@/lib/mfa-policy';

export function MfaPolicyControl({
  value,
  minimum,
  disabled,
  onChange,
}: {
  value: MfaPolicy;
  minimum: MfaPolicy;
  disabled?: boolean;
  onChange: (value: MfaPolicy) => void;
}) {
  const id = useId();
  return (
    <div className="w-full space-y-5">
      <div className="space-y-2">
        <label htmlFor={`${id}-mfa`} className="text-sm font-medium">
          Two-factor authentication policy
        </label>
        <DescribedSelect
          id={`${id}-mfa`}
          value={value}
          onValueChange={onChange}
          options={mfaPolicyOptions(minimum).map((option) => ({
            ...option,
            description: mfaPolicyDescription(option.value),
          }))}
          disabled={disabled || minimum === MfaPolicy.RequiredForAllUsers}
          className="w-full max-w-lg"
        />
        {minimum !== MfaPolicy.Optional && (
          <p className="text-xs leading-relaxed text-muted-foreground">
            The minimum policy is set by server configuration.
          </p>
        )}
      </div>
    </div>
  );
}
