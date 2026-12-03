import { useState } from 'react';
import { ClearScopeContext } from './tile';
import { RangeField, ScopeField } from './display-controls';
import { DashboardGrid } from './grid';
import type { DashboardConfiguration } from '@/api/generated/api.types';

const NO_TAGS: string[] = [];

export function useDashboardView(config: DashboardConfiguration | undefined) {
  const [scopeOverride, setScopeOverride] = useState<{ base: string; tags: string[] }>();
  const [rangeOverride, setRangeOverride] = useState<{ base: number; range: number }>();
  const configTags = config?.tags ?? NO_TAGS;
  const configRange = config?.rangeMinutes ?? 0;
  const base = JSON.stringify(configTags);
  return {
    tags: scopeOverride?.base === base ? scopeOverride.tags : configTags,
    range: rangeOverride?.base === configRange ? rangeOverride.range : configRange,
    setTags: (tags: string[]) => setScopeOverride({ base, tags }),
    setRange: (range: number) => setRangeOverride({ base: configRange, range }),
  };
}

export type DashboardViewState = ReturnType<typeof useDashboardView>;

export function DashboardScopeControl({ config, view }: { config: DashboardConfiguration; view: DashboardViewState }) {
  if (config.widgets.length === 0) return null;
  return <ScopeField label="Tags:" value={view.tags} change={view.setTags} />;
}

export function DashboardRangeControl({ config, view }: { config: DashboardConfiguration; view: DashboardViewState }) {
  if (!config.widgets.some((w) => w.settings.kind === 'Metrics')) return null;
  return <RangeField value={view.range} change={view.setRange} />;
}

export function DashboardView({
  config,
  view,
  editing = false,
  onAddWidget,
}: {
  config: DashboardConfiguration;
  view: DashboardViewState;
  editing?: boolean;
  onAddWidget?: () => void;
}) {
  return (
    <ClearScopeContext.Provider value={() => view.setTags([])}>
      <DashboardGrid
        configuration={{ ...config, tags: view.tags, rangeMinutes: view.range }}
        inactive={editing}
        onAddWidget={onAddWidget}
      />
    </ClearScopeContext.Provider>
  );
}
