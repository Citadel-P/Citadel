import { CitadelIcons } from '@/lib/icons';
import { Box, ChevronDown, ChevronRight, Ellipsis, Home, Rocket, Server, SlidersHorizontal } from 'lucide-react';
import { useId, useMemo, useState, type ReactNode } from 'react';
import type { ColumnDef, StockFeatures } from '@tanstack/react-table';
import { defineField, defineGroupField, defineSection, FieldInput, FormShell } from '@/components/custom/form-builder';
import { ResourceDetailHeader } from '@/components/custom/resource-detail-header';
import { resourceTabBarClassName, resourceTabTriggerClassName } from '@/components/custom/resource-tabs';
import { StateBadge } from '@/components/custom/state-badge';
import { StateIndicator } from '@/components/custom/state-indicator';
import { Button } from '@/components/ui/button';
import { ButtonGroup } from '@/components/ui/button-group';
import { Checkbox } from '@/components/ui/checkbox';
import { DataTable, pageSelectionState } from '@/components/ui/data-table';
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle, SheetTrigger } from '@/components/ui/sheet';
import { SidebarMenu, SidebarMenuButton, SidebarMenuItem } from '@/components/ui/sidebar';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { PageTitle } from '@/features/tags/components';
import { ResourceHeader } from '@/pages/resource-header';
import { ResourceSkeleton } from '@/pages/resource-skeleton';

type ContainerRow = {
  id: string;
  name: string;
  state: 'Running' | 'Exited';
  children?: ContainerRow[];
};

const containers: ContainerRow[] = [
  {
    id: 'storefront',
    name: 'storefront',
    state: 'Running',
    children: [
      { id: 'web', name: 'web', state: 'Running' },
      { id: 'redis', name: 'redis', state: 'Running' },
    ],
  },
  { id: 'worker', name: 'worker', state: 'Exited' },
];

const columns: ColumnDef<StockFeatures, ContainerRow>[] = [
  {
    id: 'select',
    header: ({ table }) => (
      <Checkbox
        aria-label="Select all containers"
        checked={pageSelectionState(table)}
        onCheckedChange={(checked) => table.toggleAllPageRowsSelected(checked === true)}
      />
    ),
    cell: ({ row }) => (
      <Checkbox
        aria-label={`Select ${row.original.name}`}
        checked={row.getIsSelected() || (row.getIsSomeSelected() && 'indeterminate')}
        onCheckedChange={(checked) => row.toggleSelected(checked === true)}
      />
    ),
  },
  {
    accessorKey: 'name',
    header: 'Name',
    cell: ({ row }) => (
      <div className="flex items-center gap-2">
        {row.getCanExpand() ? (
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={`${row.getIsExpanded() ? 'Collapse' : 'Expand'} ${row.original.name}`}
            aria-expanded={row.getIsExpanded()}
            onClick={row.getToggleExpandedHandler()}>
            {row.getIsExpanded() ? <ChevronDown /> : <ChevronRight />}
          </Button>
        ) : (
          <span className="w-7" />
        )}
        <StateIndicator kind="container" value={row.original.state} />
        {row.original.name}
      </div>
    ),
  },
  {
    accessorKey: 'state',
    header: 'State',
    cell: ({ row }) => <StateBadge kind="container" value={row.original.state} />,
  },
  {
    id: 'actions',
    cell: ({ row }) => (
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button variant="ghost" size="icon-sm" aria-label={`${row.original.name} actions`}>
            <Ellipsis />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuItem onSelect={() => row.toggleSelected(!row.getIsSelected())}>
            {row.getIsSelected() ? 'Deselect row' : 'Select row'}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    ),
  },
];

export function PagePatterns({ mode }: { mode: 'light' | 'dark' }) {
  return (
    <>
      <LoadingPattern title="Resource list" variant="list">
        <ContainerList />
      </LoadingPattern>
      <LoadingPattern title="Resource detail and edit" variant="edit">
        <DeploymentDetail mode={mode} />
      </LoadingPattern>
      <NavigationAndOverlays />
    </>
  );
}

function LoadingPattern({
  title,
  variant,
  children,
}: {
  title: string;
  variant: 'list' | 'edit';
  children: ReactNode;
}) {
  const [loading, setLoading] = useState(false);
  const titleId = useId();
  return (
    <section aria-labelledby={titleId} className="flex min-w-0 flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 id={titleId} className="text-sm font-semibold">
          {title}
        </h3>
        <label htmlFor={`${titleId}-loading`} className="flex items-center gap-2 text-xs text-muted-foreground">
          <Switch id={`${titleId}-loading`} checked={loading} onCheckedChange={setLoading} />
          Loading layout
        </label>
      </div>
      {loading ? <ResourceSkeleton variant={variant} embedded /> : children}
    </section>
  );
}

function ContainerList() {
  const [search, setSearch] = useState('');
  const filter = search.trim().toLowerCase();
  const rows = useMemo(
    () =>
      containers.flatMap((row) => {
        if (row.name.includes(filter)) return [row];
        const children = row.children?.filter((child) => child.name.includes(filter));
        return children?.length ? [{ ...row, children }] : [];
      }),
    [filter],
  );
  return (
    <div className="flex min-w-0 flex-col gap-(--section-gap) [&_[data-slot=table-container]]:rounded-t-none [&_[data-slot=table-container]]:border-t-0 [&_[data-slot=table-header]_tr]:bg-sidebar!">
      <ResourceHeader
        type="Container"
        title="Containers"
        icon={Box}
        subtitle="Monitor container state and resource usage."
        count={rows.length}
        total={containers.length}
        showSearch
        joined
        onSearch={setSearch}
      />
      <DataTable
        columns={columns}
        data={rows}
        isLoading={false}
        getSubRows={(row) => row.children}
        getRowClassName={(row) => (row.depth ? 'bg-muted/30 even:bg-muted/30 hover:bg-muted/50' : undefined)}
      />
    </div>
  );
}

type DeploymentConfig = { image: string; network: string };

function DeploymentDetail({ mode }: { mode: 'light' | 'dark' }) {
  const [running, setRunning] = useState(true);
  const [configuration, setConfiguration] = useState<DeploymentConfig>({ image: 'nginx:alpine', network: 'bridge' });
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <ResourceDetailHeader
        icon={<Rocket className="size-5" />}
        description={<p className="text-sm text-muted-foreground">Public storefront.</p>}
        actions={
          <ButtonGroup aria-label="Deployment actions">
            <Button variant="outline" disabled={running} onClick={() => setRunning(true)}>
              Start
            </Button>
            <Button variant="outline" disabled={!running} onClick={() => setRunning(false)}>
              Stop
            </Button>
            <Button variant="destructive-outline" disabled>
              Delete
            </Button>
          </ButtonGroup>
        }>
        <div className="flex flex-wrap items-center gap-2">
          <PageTitle>storefront</PageTitle>
          <StateBadge value={running ? 'Healthy' : 'Stopped'} />
        </div>
      </ResourceDetailHeader>
      <Tabs defaultValue="config">
        <div className={resourceTabBarClassName}>
          <TabsList aria-label="Resource sections" className="h-auto min-w-0 border-0">
            <TabsTrigger value="config" className={resourceTabTriggerClassName}>
              <SlidersHorizontal /> Config
            </TabsTrigger>
            <TabsTrigger value="container" className={resourceTabTriggerClassName}>
              <Box /> Container
            </TabsTrigger>
          </TabsList>
        </div>
        <TabsContent value="config" className="mt-3 min-w-0">
          <DeploymentForm mode={mode} configuration={configuration} onSave={setConfiguration} />
        </TabsContent>
        <TabsContent value="container" className="mt-3 rounded-lg border p-(--surface-padding) text-sm">
          <StateBadge kind="container" value={running ? 'Running' : 'Exited'} />
        </TabsContent>
      </Tabs>
    </div>
  );
}

function DeploymentForm({
  mode,
  configuration,
  onSave,
}: {
  mode: 'light' | 'dark';
  configuration: DeploymentConfig;
  onSave: (configuration: DeploymentConfig) => void;
}) {
  const [update, setUpdate] = useState<Partial<DeploymentConfig>>({});
  const schema = useMemo(
    () => ({
      general: defineSection<DeploymentConfig>({
        items: [
          defineGroupField({
            id: `design-${mode}-image`,
            label: 'Image',
            navigation: { icon: CitadelIcons.Image },
            items: [
              defineField({
                id: `design-${mode}-image-name`,
                key: 'image',
                label: 'Image',
                required: true,
                render: (value, onChange) => <FieldInput value={value} onChange={(image) => onChange({ image })} />,
              }),
            ],
          }),
          defineGroupField({
            id: `design-${mode}-network`,
            label: 'Networks',
            navigation: { icon: CitadelIcons.Network },
            items: [
              defineField({
                id: `design-${mode}-network-name`,
                key: 'network',
                label: 'Network',
                render: (value, onChange) => <FieldInput value={value} onChange={(network) => onChange({ network })} />,
              }),
            ],
          }),
        ],
      }),
    }),
    [mode],
  );

  return (
    <FormShell
      title="Deployment configuration"
      schema={schema}
      original={configuration}
      update={update}
      setUpdate={setUpdate}
      onSave={async (value) => onSave(value)}
    />
  );
}

function NavigationAndOverlays() {
  const [current, setCurrent] = useState('Home');
  const [name, setName] = useState('storefront');
  const nameInputId = useId();
  return (
    <section className="flex min-w-0 flex-col gap-3">
      <h3 className="text-sm font-semibold">Navigation and overlays</h3>
      <div className="grid min-w-0 gap-4 rounded-lg border bg-sidebar p-(--surface-padding) sm:grid-cols-[minmax(0,10rem)_1fr]">
        <nav aria-label="Example sidebar">
          <SidebarMenu>
            {(
              [
                ['Home', Home],
                ['Deployments', Rocket],
                ['Platforms', Server],
              ] as const
            ).map(([label, Icon]) => {
              const active = current === label;
              return (
                <SidebarMenuItem key={label}>
                  <SidebarMenuButton
                    type="button"
                    isActive={active}
                    aria-current={active ? 'page' : undefined}
                    onClick={() => setCurrent(label)}>
                    <Icon className="size-3.5" aria-hidden="true" />
                    {label}
                  </SidebarMenuButton>
                </SidebarMenuItem>
              );
            })}
          </SidebarMenu>
        </nav>

        <div className="flex min-w-0 flex-wrap items-start gap-2">
          <Dialog>
            <DialogTrigger asChild>
              <Button variant="outline">Open dialog</Button>
            </DialogTrigger>
            <DialogContent>
              <DialogHeader>
                <DialogTitle icon={CitadelIcons.Deployment}>Rename example deployment</DialogTitle>
                <DialogDescription>Changes apply only to this preview.</DialogDescription>
              </DialogHeader>
              <RenameExample id={nameInputId} name={name} onRename={setName} />
            </DialogContent>
          </Dialog>
          <Sheet>
            <SheetTrigger asChild>
              <Button variant="outline">Open sheet</Button>
            </SheetTrigger>
            <SheetContent>
              <SheetHeader>
                <SheetTitle>{name}</SheetTitle>
                <SheetDescription>Deployment details</SheetDescription>
              </SheetHeader>
              <div className="space-y-2 px-4 text-sm">
                <StateBadge value="Healthy" />
                <p className="text-muted-foreground">Running on production-docker.</p>
              </div>
            </SheetContent>
          </Sheet>
        </div>
      </div>
    </section>
  );
}

function RenameExample({ id, name, onRename }: { id: string; name: string; onRename: (name: string) => void }) {
  const [value, setValue] = useState(name);
  return (
    <>
      <label htmlFor={id} className="space-y-2 text-sm">
        <span>Name</span>
        <FieldInput id={id} value={value} onChange={setValue} />
      </label>
      <DialogFooter>
        <DialogClose asChild>
          <Button variant="outline">Cancel</Button>
        </DialogClose>
        <DialogClose asChild>
          <Button disabled={!value.trim()} onClick={() => onRename(value.trim())}>
            Save
          </Button>
        </DialogClose>
      </DialogFooter>
    </>
  );
}
