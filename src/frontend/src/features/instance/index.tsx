import { Wrench, ServerCog, Activity, CalendarClock, ListTodo, SlidersHorizontal } from 'lucide-react';
import type { TabbedResourceComponents } from '@/pages/types';
import { BackToTop } from '@/components/custom/back-to-top';
import { InstanceRestartButton } from './restart';
import { InstanceJobs } from './jobs';
import { InstanceSchedules } from './schedules';
import { InstanceActivities } from './activities';
import { InstanceSettingsForm } from './settings';
import { InstanceTools } from './tools';

export const InstanceComponents: TabbedResourceComponents = {
  Icon: ServerCog,
  access: 'administrator',
  showTaskSheet: true,
  SubHeader: BackToTop,
  header: {
    subtitle: 'Configuration and runtime diagnostics for this Core.',
    variant: 'plain',
    showSearch: false,
    showAdd: false,
  },
  Tabs: [
    {
      label: 'Config',
      Icon: SlidersHorizontal,
      slug: 'config',
      Content: InstanceSettingsForm,
      Header: { Extra: InstanceRestartButton },
    },
    { label: 'Tools', Icon: Wrench, slug: 'tools', Content: InstanceTools },
    { label: 'Jobs', Icon: ListTodo, slug: 'jobs', Content: InstanceJobs },
    { label: 'Schedules', Icon: CalendarClock, slug: 'schedules', Content: InstanceSchedules },
    { label: 'Activities', Icon: Activity, slug: 'activities', Content: InstanceActivities },
  ],
};
