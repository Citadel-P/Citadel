import * as React from 'react';
import * as TabsPrimitive from '@radix-ui/react-tabs';

import { ActiveIndicator } from '@/components/ui/active-indicator';
import { cn } from '@/lib/utils';

function Tabs({ className, ...props }: React.ComponentProps<typeof TabsPrimitive.Root>) {
  return <TabsPrimitive.Root data-slot="tabs" className={cn('flex min-w-0 flex-col gap-2', className)} {...props} />;
}

function TabsList({
  className,
  indicatorClassName,
  children,
  ...props
}: React.ComponentProps<typeof TabsPrimitive.List> & { indicatorClassName?: string }) {
  return (
    <TabsPrimitive.List
      data-slot="tabs-list"
      className={cn(
        'relative inline-flex h-9 items-center justify-start overflow-y-hidden rounded-none border-b border-border bg-transparent p-0 text-foreground max-md:scrollbar-none max-md:[&::-webkit-scrollbar]:hidden',
        className,
      )}
      {...props}>
      <ActiveIndicator
        variant="underline"
        activeSelector='[data-slot="tabs-trigger"][data-state="active"]'
        className={indicatorClassName}
      />
      {children}
    </TabsPrimitive.List>
  );
}

function TabsTrigger({ className, ...props }: React.ComponentProps<typeof TabsPrimitive.Trigger>) {
  return (
    <TabsPrimitive.Trigger
      data-slot="tabs-trigger"
      className={cn(
        "relative inline-flex h-9 items-center justify-center gap-2 rounded-none bg-transparent px-3 py-0 text-sm font-normal whitespace-nowrap text-foreground shadow-none transition-colors duration-150 hover:bg-muted/30 focus-visible:bg-muted/30 focus-visible:outline-none disabled:pointer-events-none disabled:opacity-50 data-[state=active]:bg-transparent data-[state=active]:font-medium data-[state=active]:text-foreground data-[state=active]:shadow-none data-[state=active]:hover:bg-transparent motion-reduce:transition-none [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
        className,
      )}
      {...props}
    />
  );
}

function TabsContent({ className, ...props }: React.ComponentProps<typeof TabsPrimitive.Content>) {
  return (
    <TabsPrimitive.Content
      data-slot="tabs-content"
      className={cn(
        'flex-1 outline-none',
        'data-[state=active]:animate-in data-[state=active]:fade-in-0 data-[state=active]:slide-in-from-bottom-1 data-[state=active]:duration-200 motion-reduce:data-[state=active]:animate-none',
        className,
      )}
      {...props}
    />
  );
}

export { Tabs, TabsList, TabsTrigger, TabsContent };
