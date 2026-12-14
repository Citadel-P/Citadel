import { Check, LoaderCircle, Minus, X } from 'lucide-react';
import { cn } from '@/lib/utils';

export type WizardStep = { id: string; title: string; description?: string; skipped?: boolean };

type StepProgress = 'active' | 'failed' | 'complete';

function stepState(step: WizardStep, index: number, current: number, progress?: StepProgress) {
  if (step.skipped) return { state: 'skipped', Icon: Minus };
  if (index < current) return { state: 'completed', Icon: Check };
  if (index !== current) return { state: 'upcoming' };
  if (progress === 'failed') return { state: 'failed', Icon: X };
  return { state: 'current step', Icon: progress ? LoaderCircle : undefined };
}

/** Displays progress; only completed steps can be revisited without validation. */
export function StepIndicator({
  steps,
  currentStep,
  onStepChange,
  disabled = false,
  label = 'Steps',
  progress,
}: {
  steps: readonly WizardStep[];
  currentStep: string;
  onStepChange?: (id: string) => void;
  disabled?: boolean;
  label?: string;
  progress?: StepProgress;
}) {
  const currentIndex = progress === 'complete' ? steps.length : steps.findIndex((step) => step.id === currentStep);

  return (
    <nav aria-label={label}>
      <ol className={cn('flex gap-3 sm:gap-5', progress && 'gap-1 sm:gap-3')}>
        {steps.map((step, index) => {
          const { state, Icon } = stepState(step, index, currentIndex, progress);
          const completed = state === 'completed';
          const failed = state === 'failed';
          const active = state === 'current step';
          const content = (
            <>
              <span
                aria-hidden="true"
                className={cn(
                  'flex size-7 shrink-0 items-center justify-center rounded-full border text-xs font-semibold transition-colors motion-reduce:transition-none sm:size-8',
                  'border-border bg-background text-muted-foreground',
                  completed && 'border-primary/25 bg-primary/10 text-primary',
                  failed && 'border-status-danger-border bg-status-danger-subtle text-status-danger-foreground',
                  active &&
                    (progress
                      ? 'border-status-info-border bg-status-info-subtle text-status-info-foreground'
                      : 'border-primary bg-primary text-primary-foreground'),
                )}>
                {Icon ? <Icon className={cn('size-3.5', active && 'motion-safe:animate-spin')} /> : index + 1}
              </span>
              <span className="min-w-0">
                <span
                  className={cn(
                    'block wrap-anywhere text-xs font-medium sm:text-sm',
                    failed ? 'text-status-danger-foreground' : active ? 'text-foreground' : 'text-muted-foreground',
                  )}>
                  {step.title}
                </span>
                {step.description && (
                  <span className="mt-0.5 hidden text-xs text-muted-foreground lg:block">{step.description}</span>
                )}
                <span className={step.skipped ? 'block text-2xs text-muted-foreground' : 'sr-only'}>
                  {step.skipped ? 'Skipped' : ` — ${state}`}
                </span>
              </span>
            </>
          );

          return (
            <li
              key={step.id}
              aria-current={active ? 'step' : undefined}
              className={cn(
                'flex min-w-0 flex-1 items-center gap-3 last:flex-initial sm:gap-5',
                progress && 'sm:gap-3',
              )}>
              {completed && onStepChange ? (
                <button
                  type="button"
                  disabled={disabled}
                  onClick={() => onStepChange(step.id)}
                  aria-label={`Back to ${step.title}`}
                  className="flex min-w-0 flex-col items-start gap-2 rounded-md text-left outline-none transition-opacity hover:opacity-75 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-4 disabled:pointer-events-none disabled:opacity-50 motion-reduce:transition-none sm:flex-row sm:items-center sm:gap-3">
                  {content}
                </button>
              ) : (
                <span className="flex min-w-0 flex-col items-start gap-2 sm:flex-row sm:items-center sm:gap-3">
                  {content}
                </span>
              )}
              {index < steps.length - 1 && (
                <span
                  aria-hidden="true"
                  className={cn('hidden h-px min-w-3 flex-1 sm:block', completed ? 'bg-primary/30' : 'bg-border')}
                />
              )}
            </li>
          );
        })}
      </ol>
    </nav>
  );
}
