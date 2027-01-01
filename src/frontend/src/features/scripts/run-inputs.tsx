import { parameterValueError } from '@/lib/parameters';
import { createContext, useState, type ReactNode } from 'react';
import { Info, Play, RotateCcw, TestTube2 } from 'lucide-react';
import { CitadelIcons } from '@/lib/icons';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { argsTooLarge } from './contract';
import { ParameterField, ParameterValue } from '@/components/custom/parameter-value';

type Request = {
  name: string;
  inputs: Record<string, string>;
  // The list exposes default names only. Detail and draft views have values.
  defaults: string[] | Record<string, unknown>;
  submit: (args: Record<string, unknown>) => void;
};

// Keep this dialog above the table. Selecting Run dismisses its dropdown.
export const RequestInputs = createContext<((request: Request) => void) | null>(null);

export function ScriptRunProvider({ children }: { children: ReactNode }) {
  const [request, setRequest] = useState<Request>();
  return (
    <RequestInputs.Provider value={setRequest}>
      {children}
      {request && <ScriptInputsDialog {...request} close={() => setRequest(undefined)} />}
    </RequestInputs.Provider>
  );
}

export function ScriptInputsDialog({
  name,
  inputs,
  defaults,
  submit,
  close,
  test,
}: Request & { close: () => void; test?: boolean }) {
  const [values, setValues] = useState<Record<string, unknown>>({});
  const args: Record<string, unknown> = {};
  const fields = Object.entries(inputs).map(([name, type]) => {
    const optional = Array.isArray(defaults) ? defaults.includes(name) : Object.hasOwn(defaults, name);
    const fallback = optional && !Array.isArray(defaults) ? defaults[name] : undefined;
    const override = Object.hasOwn(values, name) ? values[name] : undefined;
    const unchanged = Array.isArray(override)
      ? JSON.stringify(override) === JSON.stringify(fallback)
      : override === fallback;
    const supplied = override !== undefined && override !== '' && !unchanged;
    if (supplied) args[name] = override;
    const error = supplied ? parameterValueError(type, override) : null;
    return { name, type, value: override ?? fallback, optional, fallback, error, supplied };
  });
  const invalid = fields.some(({ error, supplied, optional }) => error || (!supplied && !optional));
  const tooLarge = !invalid && argsTooLarge(Array.isArray(defaults) ? args : { ...defaults, ...args });
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}>
      <DialogContent scrollBody>
        <DialogHeader>
          <DialogTitle icon={CitadelIcons.Script}>
            <span className="sr-only">{test ? 'Test' : 'Run'} </span>
            {name}
          </DialogTitle>
          <DialogDescription>
            {test ? 'Test your draft without saving changes.' : 'Override inputs for this run only.'}
          </DialogDescription>
        </DialogHeader>
        <DialogBody className="space-y-4">
          {fields.map(({ name, type, value, optional, fallback, supplied, error }) => {
            const change = (next: unknown) => setValues((prev) => ({ ...prev, [name]: next }));
            const placeholder = type === 'number' ? 'Enter a number' : 'Enter a value';
            return (
              <ParameterField
                key={name}
                name={name}
                type={type}
                required={!optional}
                action={
                  optional &&
                  (supplied ? (
                    <Button
                      type="button"
                      variant="link"
                      size="xs"
                      aria-label={'Reset ' + name + ' to default'}
                      onClick={() => change(undefined)}>
                      <RotateCcw /> Reset
                    </Button>
                  ) : fallback !== undefined ? (
                    'Default'
                  ) : type === 'string[]' ? (
                    'Saved default'
                  ) : (
                    'Optional'
                  ))
                }>
                <ParameterValue
                  name={name}
                  type={type}
                  value={value}
                  savedDefault={optional && fallback === undefined}
                  placeholder={optional ? String(fallback ?? 'Saved default') || 'Empty text' : placeholder}
                  onChange={change}
                  onBlur={value === '' && fallback !== undefined ? () => change(undefined) : undefined}
                />
                {type === 'string[]' && value === undefined && (
                  <Button type="button" variant="link" size="xs" onClick={() => change([])}>
                    Use empty list
                  </Button>
                )}
                {Array.isArray(value) && !value.length && (
                  <span className="text-xs text-muted-foreground">Empty list</span>
                )}
                {error && (
                  <p className="text-xs text-destructive" role="alert">
                    {error}
                  </p>
                )}
              </ParameterField>
            );
          })}
          {tooLarge && (
            <p className="text-xs text-destructive" role="alert">
              Inputs cannot exceed 64 KiB.
            </p>
          )}
          <p className="flex items-start gap-1.5 text-xs text-muted-foreground">
            <Info className="mt-0.5 size-3.5 shrink-0" />
            Inputs are stored with this run. Do not enter secrets.
          </p>
        </DialogBody>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={close}>
            Cancel
          </Button>
          <Button
            type="button"
            disabled={invalid || tooLarge}
            onClick={() => {
              close();
              submit(args);
            }}>
            {test ? <TestTube2 /> : <Play />}
            {test ? 'Test Draft' : 'Run Script'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
