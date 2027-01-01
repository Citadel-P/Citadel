/**
 * Categorical colors identify a kind of thing (a resource type, an integration, a metric)
 * and never a state; states use status-tone.ts. This module and the chart series palettes
 * are the only places raw Tailwind palette classes are allowed (see src/test/architecture.test.ts).
 */
export type CategoryHue =
  'sky' | 'blue' | 'emerald' | 'teal' | 'cyan' | 'violet' | 'orange' | 'amber' | 'pink' | 'zinc';

type CategoryColor = {
  /** Icon or text accent. */
  icon: string;
  /** Solid fill for legend swatches and bars. */
  fill: string;
  /** Tinted chip with readable text. */
  chip: string;
  /** Solid tile behind a white logo or glyph. */
  tile: string;
};

export const categoryColors: Record<CategoryHue, CategoryColor> = {
  sky: {
    icon: 'text-sky-500',
    fill: 'bg-sky-500',
    chip: 'border-sky-500/15 bg-sky-500/10 text-sky-800 dark:text-sky-400',
    tile: 'border-sky-600/10 bg-sky-600',
  },
  blue: {
    icon: 'text-blue-500',
    fill: 'bg-blue-500',
    chip: 'border-blue-500/15 bg-blue-500/10 text-blue-800 dark:text-blue-400',
    tile: 'border-blue-600/10 bg-blue-600',
  },
  emerald: {
    icon: 'text-emerald-500',
    fill: 'bg-emerald-500',
    chip: 'border-emerald-500/15 bg-emerald-500/10 text-emerald-800 dark:text-emerald-400',
    tile: 'border-emerald-600/10 bg-emerald-600',
  },
  teal: {
    icon: 'text-teal-500',
    fill: 'bg-teal-500',
    chip: 'border-teal-500/15 bg-teal-500/10 text-teal-800 dark:text-teal-400',
    tile: 'border-teal-600/10 bg-teal-600',
  },
  cyan: {
    icon: 'text-cyan-500',
    fill: 'bg-cyan-500',
    chip: 'border-cyan-500/15 bg-cyan-500/10 text-cyan-800 dark:text-cyan-400',
    tile: 'border-cyan-600/10 bg-cyan-600',
  },
  violet: {
    icon: 'text-violet-500',
    fill: 'bg-violet-500',
    chip: 'border-violet-500/15 bg-violet-500/10 text-violet-800 dark:text-violet-400',
    tile: 'border-violet-600/10 bg-violet-600',
  },
  orange: {
    icon: 'text-orange-500',
    fill: 'bg-orange-500',
    chip: 'border-orange-500/15 bg-orange-500/10 text-orange-800 dark:text-orange-400',
    tile: 'border-orange-600/10 bg-orange-600',
  },
  amber: {
    icon: 'text-amber-500',
    fill: 'bg-amber-500',
    chip: 'border-amber-500/15 bg-amber-500/10 text-amber-800 dark:text-amber-400',
    tile: 'border-amber-600/10 bg-amber-600',
  },
  pink: {
    icon: 'text-pink-500',
    fill: 'bg-pink-500',
    chip: 'border-pink-500/15 bg-pink-500/10 text-pink-800 dark:text-pink-400',
    tile: 'border-pink-600/10 bg-pink-600',
  },
  zinc: {
    icon: 'text-zinc-500',
    fill: 'bg-zinc-500',
    chip: 'border-zinc-500/15 bg-zinc-500/10 text-zinc-800 dark:text-zinc-400',
    tile: 'border-zinc-900/10 bg-zinc-900',
  },
};

/** One identity color per resource type, shared by icons, legends and chips. */
export const resourceTypeHue = {
  platforms: 'sky',
  containers: 'emerald',
  deployments: 'sky',
  stacks: 'violet',
  services: 'blue',
  images: 'orange',
  volumes: 'amber',
  networks: 'cyan',
  backups: 'teal',
  gitRepositories: 'orange',
  webhooks: 'pink',
  workflows: 'blue',
  scripts: 'amber',
  builds: 'cyan',
  license: 'violet',
  updates: 'blue',
} as const satisfies Record<string, CategoryHue>;

export type CategorizedResource = keyof typeof resourceTypeHue;

export const resourceColor = (resource: CategorizedResource) => categoryColors[resourceTypeHue[resource]];
