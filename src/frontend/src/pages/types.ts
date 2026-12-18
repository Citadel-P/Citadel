import type { ResourceReadState } from '@/components/custom/resource-read-error';
import { ResourceCapabilitiesView } from '@/api/generated/api.types';

type ResourceContentProps<T = any> = {
  items: any;
  actions: Record<string, DropdownActionComponent<T>>;
  isLoading: boolean;
  isFiltered?: boolean;
  search?: string;
  realtimeGroup?: string;
};

interface BaseResourceComponents<T = any> {
  /** Hide restricted content until the current profile is authorized; the API enforces access. */
  access?: 'administrator';

  /** Override the default task sheet for resources without task actions. */
  showTaskSheet?: boolean;

  /** Optional configuration for header */
  header?: HeaderOptions;

  /** Optional subheader */
  SubHeader?: React.FC;

  /** Icon displayed in the page header */
  Icon?: React.ComponentType<{ className?: string }>;

  /** Wording for the unfiltered empty list; search and filter results always use the shared message. */
  emptyState?: { title?: string; description?: string };

  /** Dropdown actions for table rows */
  DropdownActions?: {
    [action: string]: DropdownActionComponent<T>;
  };

  /** Group actions for the action bar */
  GroupActions?: React.FC<{ items: any[] }>;

  /** Data hook for the resource */
  useData?: (platformId: string) => ResourceDataHookResult<T>;

  /** Optional helper to filter items by search term */
  filterItems?: (items: T[], search: string) => T[];
}

/**
 * Defines the components needed to render a regular resource page.
 */
export interface RegularResourceComponents<T = any> extends BaseResourceComponents<T> {
  /** Share page-scoped data between toolbar filters and list content. */
  Provider?: React.ComponentType<{ children: React.ReactNode }>;
  /** The main content component */
  Content: React.FC<ResourceContentProps<T>>;
  Tabs?: never;
}

/**
 * Defines the components needed to render a tabbed resource page.
 */
export interface TabbedResourceComponents<T = any> extends BaseResourceComponents<T> {
  /** Persistent controls at the right of the resource tab bar. */
  TabActions?: React.FC;
  /** Tabs configuration */
  Tabs: TabElement<T>[];
  Content?: never;
}

export type RequiredComponents<T = any> = RegularResourceComponents<T> | TabbedResourceComponents<T>;

/**
 * Encapsulates the logic and UI for the resource mutation page (Create/Edit)
 */
export interface RequiredFormComponents<T = any> {
  AddForm: {
    Header?: {
      title?: string;
    };
    /** Optional navigation above the header card. */
    Navigation?: React.FC;
    /** The component responsible for rendering the main Add form. */
    Content?: React.FC;
  };

  EditForm?: {
    /** Optional navigation above the header card. */
    Navigation?: React.FC;
    Header: {
      canEditTitle?: boolean;
      canEditDescription?: boolean;
      showDescription?: boolean;
      alignActions?: 'center' | 'start';
      Indicator: React.FC<{ resource: T }>;
      Tags?: React.FC<{ resource: T }>;
      /** An action from the header action bar to keep visible in compact mode. */
      PrimaryAction?: ButtonActionComponent<T>;
      SecondaryActions?: React.FC<{ resource: T }>;
      Footer?: React.FC<{ resource: T }>;
      ActionButtons: React.FC<{ resource: T }>;
    };
    skipMetadataUpdate?: boolean;
    supportsHeaderRename?: boolean;
    /** Optional subheader */
    SubHeader?: React.FC<{ resource: T }>;
    /** Persistent controls at the right of the resource tab bar. */
    TabActions?: React.FC<{ resource: T }>;
    /** Tabs configuration */
    Tabs: ResourceTabElement<T>[];
    /** Main Data hook for this workload */
    useData: (id: string) => ResourceFormDataHookResult;
  };
}

/**
 * Defines the components needed to render a Docker info resource page.
 */
export interface RequiredDockerInfoComponents<T = any> {
  /** Configuration for header  */
  Header: {
    Icon?: React.ComponentType<{ className?: string }>;
    Status?: React.FC<{ resource: T }>;
    Indicator?: React.FC<{ resource: T }>;
    NameSuffix?: React.FC<{ resource: T }>;
    ActionButtons: React.FC<{ resource: T }>;
  };
  /** Optional subheader */
  SubHeader?: React.FC<{ resource: T }>;
  /** Optional content rendered below the overview and any resource tabs. */
  Footer?: React.FC<{ resource: T }>;
  /** Tabs configuration for tabbed resources */
  Tabs?: ResourceTabElement<T>[];
  /** Data hook for this resource */
  useData: (platformId: string, resourceId: string) => ResourceInfoHookResult<T>;
}

/** Swarm resource details use the same page contract as Docker resource details. */
export type RequiredSwarmInfoComponents<T = any> = RequiredDockerInfoComponents<T>;

export interface ResourceDataHookResult<T> extends ResourceReadState {
  realtimeGroup?: string;
  items: T[];
  /** Filter selections retained in the URL while their corresponding column is hidden. */
  pausedFilterParams?: string[];
  /** Item count before the page's own filters, when they run inside useData. */
  total?: number;
  isLoading: boolean;
  capabilities?: ResourceCapabilitiesView;
}

export interface TabHeaderOptions {
  /** Optional left-side action buttons that appear next to the tab header */
  showSearch?: boolean;
  /** Placeholder text for the per-tab search field */
  searchPlaceholder?: string;
  /** Optional per-tab search callback */
  onSearch?: (query: string) => void;
  /** Whether to show an Add button in the tab header (right area) */
  showAdd?: boolean;
  /** Override text for the per-tab Add button */
  addButtonTitle?: string;
  /** Override URL for the per-tab Add button */
  addButtonUrl?: string;
  /** Additional custom header items (buttons, dropdowns, etc.). */
  Extra?: React.FC;
}

export interface TabElement<T> {
  /** Tab label shown in the UI */
  label: string;
  Icon?: React.ComponentType<{ className?: string }>;
  /** Optional richer label renderer. The plain label remains the route and tab value. */
  Label?: React.FC;
  /** Optional route segment used when a tab is represented in the URL */
  slug?: string;
  /** Wether this tab is disabled */
  disabled?(resource: T): boolean;
  /** Comtent for this tab */
  Content: React.FC<ResourceContentProps<T>>;
  /** Per-tab header configuration for the tab header right area */
  Header?: TabHeaderOptions;
  /** Dropdown actions for table rows */
  DropdownActions?: {
    [action: string]: DropdownActionComponent<T>;
  };
  /** Group actions for the action bar */
  GroupActions?: React.FC<{ items: any[] }>;
  /** Data hook for the resource */
  useData?: () => ResourceDataHookResult<T>;
}

export type ResourceTabContentProps<T> = {
  resource: T;
  metadataChanged?: boolean;
};

export interface ResourceTabElement<T> {
  /** Tab label shown in the UI */
  label: string;
  Icon?: React.ComponentType<{ className?: string }>;
  /** Optional route segment used when a tab is represented in the URL */
  slug?: string;
  /** Route-backed tabs can select and navigate to an existing resource URL. */
  route?: {
    href: (resource: T) => string;
    matches?: (pathname: string, resource: T) => boolean;
  };
  hidden?(resource: T): boolean;
  /** Optional count shown after the label, such as open issues. */
  Count?: React.FC<{ resource: T }>;
  /** Wether this tab is disabled */
  disabled?(resource: T): boolean;
  /** Content for tabs rendered from a single resource context */
  Content: React.FC<ResourceTabContentProps<T>>;
}

interface ResourceInfoHookResult<T> extends ResourceReadState {
  resource: T | undefined;
  isLoading: boolean;
  error?: unknown;
}

interface HeaderOptions {
  /** Custom actions beside the page title. */
  Actions?: React.FC;
  /** Presentation of the page header only. */
  variant?: 'plain' | 'card';
  /** Join the filter bar and the table into one surface. */
  joined?: boolean;
  /** Resource metadata rendered below the title and description. */
  Details?: React.FC;
  /** Override title */
  title?: string;
  /** Override subtitle */
  subtitle?: string;
  /** Plural name of the listed items when it differs from the title, e.g. "Backup Policies" on Backups. */
  itemLabel?: string;
  /** Whether to show the search field. Defaults to true. */
  showSearch?: boolean;
  /** Whether to show the "Add" button. Defaults to true. */
  showAdd?: boolean;
  /** Whether to show the tag filter control in the page header. */
  showTagFilter?: boolean;
  /** Whether to show the platform filter control in the page header. */
  showPlatformFilter?: boolean;
  /** Override add button title */
  addButtonTitle?: string;
  /** Override URL for the standard Add button. */
  addButtonUrl?: string;
  /** Additional custom header items (buttons, dropdowns, etc.). */
  Extra?: React.FC;
  /** Filters grouped on small screens, separate from always-visible toolbar actions. */
  Filters?: React.FC;
  /** Query parameters that contribute to the page's filtered state. */
  activeFilterParams?: string[];
  /** Optional add dialog opened by the standard Add button instead of navigating to an add route. */
  AddDialog?: React.FC<{ open: boolean; onOpenChange: (open: boolean) => void }>;
}

export type ActionData = {
  name: string;
  title: string;
  icon: React.ReactNode;
  description?: React.ReactNode;
  disabled?: boolean;
  loading?: boolean;
  onClick?: () => void | Promise<unknown>;
  variant?: 'link' | 'default' | 'destructive' | 'outline' | 'secondary' | 'ghost' | null | undefined;
};

export interface ResourceFormProps<T> {
  mode: 'add' | 'edit';
  resource?: T;
}

export type ButtonActionComponent<T = any> = React.FC<{ resource: T }>;
export type ButtonGroupComponent<T = any> = React.FC<{ resources: T[] }>;
export type DropdownActionComponent<T = any> = React.FC<{
  resource: T;
  onAction?: (actionKey: string, actionData?: ActionData) => void;
}>;

export type RequiredFormFields = { name: string; description?: string | null; status?: unknown };

// Resources with a single versioned PATCH can still use the standard inline editors.
export interface HeaderEdits {
  version: number;
  save: (patch: { name: string } | { description: string }) => Promise<void>;
  validateName?: (value: string) => string | null;
  validateDescription?: (value: string) => string | null;
}

export interface ResourceFormDataHookResult extends ResourceReadState {
  headerEdits?: HeaderEdits;
  item?: RequiredFormFields;
  isLoading: boolean;
}
