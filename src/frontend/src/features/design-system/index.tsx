import { useState, type ReactNode } from 'react';
import { Palette } from 'lucide-react';
import { FieldNumber, FieldSegmentedControl } from '@/components/custom/form-controls';
import { AlertMessage } from '@/components/custom/alert-message';
import { AppContent } from '@/components/custom/app-content';
import { AppearanceCustomizer } from '@/components/custom/appearance-customizer';
import { categoryColors, resourceTypeHue, type CategoryHue } from '@/components/custom/category-colors';
import { PageHeader } from '@/components/custom/page-header';
import { StepIndicator } from '@/components/custom/step-indicator';
import { TaskProgress } from '@/components/custom/task-progress';
import { StateBadge } from '@/components/custom/state-badge';
import { StateIndicator } from '@/components/custom/state-indicator';
import {
  statusBadgeClass,
  statusIconClass,
  statusIndicatorClass,
  statusTextClass,
  type StatusTone,
} from '@/components/custom/status-tone';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { PortalContainer } from '@/components/ui/portal-container';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useAppearance } from '@/lib/appearance/appearance-context';
import type { AppearancePreferences } from '@/lib/appearance/appearance-types';
import { cn } from '@/lib/utils';
import { PagePatterns } from './page-patterns';

/**
 * Development-only catalog of Citadel's design tokens and shared components.
 * Registered in router.tsx only when import.meta.env.DEV is true.
 */

const TONES: { tone: StatusTone; examples: string }[] = [
  { tone: 'success', examples: 'Running, healthy, succeeded, ready' },
  { tone: 'info', examples: 'Run or operation in progress' },
  { tone: 'queued', examples: 'Queued, pending, applying, restarting, starting' },
  { tone: 'warning', examples: 'Degraded, paused, finished with warnings' },
  { tone: 'danger', examples: 'Failed, dead, offline, rejected' },
  { tone: 'idle', examples: 'Created, uninitialized, not started' },
  { tone: 'neutral', examples: 'Stopped, cancelled, disabled' },
  { tone: 'unknown', examples: 'No current or stale observation' },
  { tone: 'special', examples: 'Outside the health scale, e.g. restricted visibility' },
];

const SURFACES = [
  ['background', 'bg-background', 'text-foreground'],
  ['card', 'bg-card', 'text-card-foreground'],
  ['popover', 'bg-popover', 'text-popover-foreground'],
  ['muted', 'bg-muted', 'text-muted-foreground'],
  ['accent', 'bg-accent', 'text-accent-foreground'],
  ['secondary', 'bg-secondary', 'text-secondary-foreground'],
  ['primary', 'bg-primary', 'text-primary-foreground'],
  ['destructive', 'bg-destructive', 'text-destructive-foreground'],
  ['code-surface', 'bg-code-surface', 'text-foreground'],
  ['sidebar', 'bg-sidebar', 'text-sidebar-foreground'],
] as const;

const TYPE_SCALE = [
  ['text-3xs', '10px', 'Dense metadata'],
  ['text-2xs', '11px', 'Labels, chips, captions'],
  ['text-xs', '12px', 'Secondary text, hints'],
  ['text-sm', '13px', 'Body and table text'],
  ['text-section', '14px', 'Form section headings'],
  ['text-md', '15px', 'Card titles and key figures'],
  ['text-base', '16px', 'Emphasized body'],
  ['text-lg', '18px', 'Section titles'],
  ['text-xl', '20px', 'Page and panel titles'],
  ['text-2xl', '24px', 'Large figures'],
] as const;

const COMPONENT_STATES = {
  container: ['Running', 'Created', 'Restarting', 'Paused', 'Exited', 'Dead', 'Offline', 'Unknown'],
  swarmTask: ['running', 'pending', 'complete', 'failed'],
  job: ['running', 'backingOff', 'failed', 'notStarted', 'stopped', 'unavailable'],
  buildRun: ['Queued', 'Running', 'Succeeded', 'Failed', 'Cancelled'],
} as const;

const HEALTH_STATES = ['Healthy', 'Starting', 'Unhealthy', 'NoCheck', 'NotRunning', 'Unknown'];

export default function DesignSystem() {
  const { preferences } = useAppearance();
  return (
    <AppContent className="flex flex-col gap-(--section-gap)">
      <PageHeader
        icon={<Palette className="size-5" />}
        title="Design system"
        description="Compare Citadel’s shared components and page patterns in light and dark mode."
        actions={<AppearanceCustomizer showLabel />}
      />
      <p className="text-xs text-muted-foreground">
        {preferences.color} accent · {preferences.font} · {preferences.radius} radius · {preferences.density} density
      </p>
      <Tabs defaultValue="foundations" className="gap-(--section-gap)">
        <TabsList aria-label="Design system sections">
          <TabsTrigger value="foundations">Foundations</TabsTrigger>
          <TabsTrigger value="patterns">Page patterns</TabsTrigger>
        </TabsList>
        <TabsContent value="foundations">
          <ModePanels color={preferences.color}>{() => <Foundations />}</ModePanels>
        </TabsContent>
        <TabsContent value="patterns">
          <ModePanels color={preferences.color}>{(mode) => <PagePatterns mode={mode} />}</ModePanels>
        </TabsContent>
      </Tabs>
    </AppContent>
  );
}

function ModePanels({
  color,
  children,
}: {
  color: AppearancePreferences['color'];
  children: (mode: 'light' | 'dark') => ReactNode;
}) {
  return (
    <div className="grid min-w-0 items-start gap-(--section-gap) 2xl:grid-cols-2">
      {(['light', 'dark'] as const).map((mode) => (
        <ModePanel key={mode} color={color} mode={mode}>
          {children(mode)}
        </ModePanel>
      ))}
    </div>
  );
}

function ModePanel({
  mode,
  color,
  children,
}: {
  mode: 'light' | 'dark';
  color: AppearancePreferences['color'];
  children: ReactNode;
}) {
  const [portalContainer, setPortalContainer] = useState<HTMLDivElement | null>(null);
  return (
    <section
      aria-label={`${mode} mode`}
      data-theme-color={color.toLowerCase()}
      style={{ colorScheme: mode }}
      className={cn(mode, 'min-w-0 rounded-lg border bg-background p-(--surface-padding) text-foreground')}>
      <h2 className="text-lg font-semibold capitalize">{mode}</h2>
      <PortalContainer.Provider value={portalContainer}>
        <div className="mt-4 flex min-w-0 flex-col gap-8">{children}</div>
        <div ref={setPortalContainer} />
      </PortalContainer.Provider>
    </section>
  );
}

function Foundations() {
  const [mode, setMode] = useState('Relative');
  const [count, setCount] = useState<number | undefined>(2);
  const [memory, setMemory] = useState<number | undefined>(512);
  return (
    <>
      <Section title="Surfaces" note="Background tokens with their paired foreground.">
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
          {SURFACES.map(([name, bg, fg]) => (
            <div key={name} className={cn('flex h-16 items-end rounded-md border p-2 text-2xs font-medium', bg, fg)}>
              {name}
            </div>
          ))}
        </div>
      </Section>

      <Section title="Status tones" note="states → status-resolver.ts → these classes (status-tone.ts).">
        <div className="divide-y rounded-md border">
          {TONES.map(({ tone, examples }) => (
            <div
              key={tone}
              className="grid grid-cols-[6rem_1fr] items-center gap-3 px-3 py-2 sm:grid-cols-[6rem_auto_auto_auto_1fr]">
              <code className="text-xs">{tone}</code>
              <span className="flex items-center gap-2">
                <span className={cn('size-2 rounded-full', statusIndicatorClass[tone])} aria-hidden="true" />
                <Palette className={cn('size-4', statusIconClass[tone])} aria-hidden="true" />
              </span>
              <span
                className={cn(
                  'inline-flex h-6 items-center rounded-md border px-2 text-xs font-medium',
                  statusBadgeClass[tone],
                )}>
                Badge
              </span>
              <span className={cn('text-sm', statusTextClass[tone])}>Inline text</span>
              <span className="text-xs text-muted-foreground max-sm:col-span-2">{examples}</span>
            </div>
          ))}
        </div>
      </Section>

      <Section title="Status components" note="StateIndicator and StateBadge resolve the same tone for a state.">
        <div className="flex flex-col gap-3">
          {Object.entries(COMPONENT_STATES).map(([kind, values]) => (
            <div key={kind} className="flex flex-wrap items-center gap-2">
              <code className="w-24 text-xs text-muted-foreground">{kind}</code>
              {values.map((value) => (
                <span key={value} className="inline-flex items-center">
                  <StateIndicator value={value} kind={kind as keyof typeof COMPONENT_STATES} />
                  <StateIndicator value={value} kind={kind as keyof typeof COMPONENT_STATES} variant="badge" />
                </span>
              ))}
            </div>
          ))}
          <div className="flex flex-wrap items-center gap-2">
            <code className="w-24 text-xs text-muted-foreground">health</code>
            {HEALTH_STATES.map((value) => (
              <StateBadge key={value} value={value} kind="health" />
            ))}
          </div>
        </div>
      </Section>

      <Section title="Task progress">
        <StepIndicator
          label="Build stages"
          progress="active"
          currentStep="prepare"
          steps={[
            { id: 'queue', title: 'Queue' },
            { id: 'prepare', title: 'Prepare' },
            { id: 'build', title: 'Build' },
            { id: 'publish', title: 'Publish', skipped: true },
          ]}
        />
        <TaskProgress label="Preparing build" />
        <TaskProgress label="Current transfer" percent={64}>
          128 MB / 200 MB
        </TaskProgress>
      </Section>

      <Section title="Alerts">
        <div className="flex flex-col gap-2">
          <AlertMessage type="success" title="Success">
            Changes were applied.
          </AlertMessage>
          <AlertMessage type="info" title="Info">
            A new version is available.
          </AlertMessage>
          <AlertMessage type="warning" title="Warning">
            The inventory observation is stale.
          </AlertMessage>
          <AlertMessage type="error" title="Error">
            The platform is unreachable.
          </AlertMessage>
        </div>
      </Section>

      <Section title="Categorical colors" note="Identify a kind of thing, never a state (category-colors.ts).">
        <div className="flex flex-wrap gap-2">
          {(Object.keys(categoryColors) as CategoryHue[]).map((hue) => (
            <span
              key={hue}
              className={cn(
                'inline-flex items-center gap-1.5 rounded-md border px-2 py-1 text-xs',
                categoryColors[hue].chip,
              )}>
              <span className={cn('size-2 rounded-full', categoryColors[hue].fill)} aria-hidden="true" />
              {hue}
            </span>
          ))}
        </div>
        <div className="mt-3 flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
          {Object.entries(resourceTypeHue).map(([resource, hue]) => (
            <span key={resource} className="inline-flex items-center gap-1.5">
              <span className={cn('size-2 rounded-full', categoryColors[hue].fill)} aria-hidden="true" />
              {resource}
            </span>
          ))}
        </div>
      </Section>

      <Section title="Type scale" note="2xs, 3xs and md inherit their line-height.">
        <div className="flex flex-col gap-1.5">
          {TYPE_SCALE.map(([className, size, use]) => (
            <div key={className} className="grid grid-cols-[5.5rem_3rem_1fr] items-baseline gap-3">
              <code className="text-xs text-muted-foreground">{className}</code>
              <span className="text-xs text-muted-foreground tabular-nums">{size}</span>
              <span className={cn('truncate', className)}>{use}</span>
            </div>
          ))}
          <div className="grid grid-cols-[5.5rem_3rem_1fr] items-baseline gap-3">
            <code className="text-xs text-muted-foreground">font-mono</code>
            <span className="text-xs text-muted-foreground">13px</span>
            <span className="truncate font-mono text-sm">sha256:4f9a1c2e7b3d · 10.0.12.4:8080</span>
          </div>
        </div>
      </Section>

      <Section title="Controls" note="Height follows density; corners follow radius.">
        <div
          role="group"
          aria-label="Buttons on the workspace surface"
          className="flex flex-wrap items-center gap-2 rounded-md border bg-sidebar p-3">
          <Button>Primary</Button>
          <Button variant="secondary">Secondary</Button>
          <Button variant="outline">Outline</Button>
          <Button variant="ghost">Ghost</Button>
          <Button variant="destructive-outline">Delete</Button>
          <Button variant="destructive">Confirm delete</Button>
          <Button variant="link">Link</Button>
          <Button variant="outline" disabled>
            Disabled
          </Button>
        </div>
        <div className="mt-3 flex flex-wrap items-center gap-2">
          <Badge>Default</Badge>
          <Badge variant="secondary">Secondary</Badge>
          <Badge variant="outline">Outline</Badge>
          <Badge variant="destructive">Destructive</Badge>
        </div>
        <div className="mt-3 flex flex-wrap items-center gap-3">
          <Input className="max-w-xs" placeholder="Input" aria-label="Example input" />
          <Switch defaultChecked aria-label="Example switch" />
          <span className="text-sm text-primary">Primary text link</span>
        </div>
      </Section>
      <Section title="Form controls">
        <FieldSegmentedControl
          aria-label="Date display"
          options={['Relative', 'Exact'].map((value) => ({ value, label: value }))}
          value={mode}
          onChange={setMode}
        />
        <FieldNumber aria-label="Replicas" stepper min={0} value={count} onChange={setCount} />
        <FieldNumber
          aria-label="Memory limit"
          min={1}
          unit="MiB"
          alternateUnit={{ label: 'GiB', factor: 1024 }}
          value={memory}
          onChange={setMemory}
        />
      </Section>
    </>
  );
}

function Section({ title, note, children }: { title: string; note?: ReactNode; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-3">
      <div>
        <h3 className="text-sm font-semibold">{title}</h3>
        {note && <p className="text-xs text-muted-foreground">{note}</p>}
      </div>
      {children}
    </div>
  );
}
