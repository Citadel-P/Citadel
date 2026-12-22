import { filterByNameAndId } from '@/lib/resource-search';
import { SectionHeader } from '@/components/custom/page-header';
import { Plus, Rss, LoaderCircle, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { RequiredComponents, ResourceDataHookResult } from '@/pages/types';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { AlertRulesTable } from './table';
import { AlertRuleFilters } from './filters';
import { useMutate, useRead } from '@/lib/hooks';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import {
  AlertDestination,
  AlertChannelInput,
  AlertChannelView,
  AlertRuleView,
  LicenseCapability,
} from '@/api/generated/api.types';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Separator } from '@radix-ui/react-dropdown-menu';
import { AlertRuleDropdownActions, AlertRuleGroupActions } from './actions';
import { resourceGroupActions } from '@/components/custom/action-bar';
import { Label } from '@/components/ui/label';
import { toast } from 'sonner';
import { FieldInput, FieldSwitch, ItemSelector } from '@/components/custom/form-builder';
import { CitadelIcons } from '@/lib/icons';
import { IntegrationAddCard, IntegrationCard } from '@/components/custom/common';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { useNavigate } from 'react-router';
import { LicensedFeatureDescription } from '@/components/custom/license-feature-indicator';
import { categoryColors } from '@/components/custom/category-colors';

const EMPTY_CHANNEL: AlertChannelInput = {
  name: '',
  alertDestination: AlertDestination.Slack,
  url: '',
  isActive: true,
};
const EMPTY_ALERT_RULES: never[] = [];

const urlFormatHelper: Record<AlertDestination, string> = {
  Generic: 'generic://example.com?template=json',
  Bark: 'bark://devicekey@host',
  Discord: 'discord://token@id',
  Email:
    'smtp://username:password@smtp.example.com:587/?from=alerts@example.com&to=ops@example.com&requirestarttls=yes',
  Gotify: 'gotify://gotify-host/token',
  Google_Chat: 'googlechat://chat.googleapis.com/v1/spaces/FOO/messages?key=bar&token=baz',
  IFTTT: 'ifttt://key/?events=event1[,event2,...]&value1=value1&value2=value2&value3=value3',
  Join: 'join://shoutrrr:api-key@join/?devices=device1[,device2,...][&icon=icon]',
  Lark: 'lark://host/token?secret=secret',
  Mattermost: 'mattermost://[username@]mattermost-host/token[/channel]',
  Matrix: 'matrix://username:password@host:port/[?rooms=!roomID1[,roomAlias2]]',
  Ntfy: 'ntfy://:accesstoken@host/topic',
  OpsGenie: 'opsgenie://host/token?responders=responder1[,responder2]_',
  Pushbullet: 'pushbullet://api-token[/device/#channel/email]',
  Pushover: 'pushover://shoutrrr:apiToken@userKey/?devices=device1[,device2,...]',
  Rocketchat: 'rocketchat://[username@]rocketchat-host/token[/channel|@recipient]',
  Signal: 'signal://[user[:password]@]host[:port]/source_phone/recipient1[,recipient2,...]',
  Slack: 'slack://[botname@]token-a/token-b/token-c',
  Teams: 'teams://?host=<percent-encoded-workflow-url>',
  Telegram: 'telegram://token@telegram?chats=@channel-1[,chat-id-1,...]',
  WeCom: 'wecom://key',
  Zulip_Chat: 'zulip://bot-mail:bot-key@zulip-domain/?stream=name-or-id&topic=name',
};

const getInitialInput = (c?: AlertChannelView): AlertChannelInput =>
  c
    ? {
        name: c.name,
        alertDestination: c.alertDestination,
        url: '',
        isActive: c.isActive,
      }
    : { ...EMPTY_CHANNEL };

const getDestinationColor = (dest: AlertDestination) => {
  switch (dest) {
    case AlertDestination.Slack:
      return 'bg-[#4A154B] border-[#4A154B]/10';
    case AlertDestination.Discord:
      return 'bg-[#5865F2] border-[#5865F2]/10';
    case AlertDestination.Generic:
      return categoryColors.blue.tile;
    default:
      return categoryColors.zinc.tile;
  }
};

function useAlertChannels() {
  const { data, refetch } = useRead('listAlertChannels');
  const channels = data?.data?.channels ?? [];
  const capabilities = data?.data.capabilities;

  const { mutateAsync: verify, isPending: verifying } = useMutate('verifyAlertChannel');
  const { mutateAsync: create, isPending: creating } = useMutate('createAlertChannel');
  const { mutateAsync: update, isPending: updating } = useMutate('updateAlertChannel');
  const { mutateAsync: deleteChannels, isPending: deleting } = useMutate('deleteAlertChannels');

  const save = async (editing: AlertChannelView | null, input: AlertChannelInput) => {
    if (!input.name) throw new Error('Channel name is required.');
    if (!input.url && editing?.alertDestination !== input.alertDestination) {
      throw new Error('Channel URL is required.');
    }

    if (editing) {
      await update({ id: editing.id, data: { ...input, url: input.url || undefined } });
    } else {
      await create({ data: input });
    }

    await refetch();
  };

  const removeChannel = async (id: string) => {
    await deleteChannels({ ids: [id] } as any);
    await refetch();
  };

  const verifyChannel = async (dest: AlertDestination, name: string, url: string) => {
    if (!url) {
      toast.error('Channel URL is required to verify.');
      throw new Error('Channel URL is required to verify.');
    }
    await verify({ data: { alertDestination: dest, name, url } });
  };

  return {
    channels,
    capabilities,
    save,
    verifyChannel,
    removeChannel,
    verifying,
    saving: creating || updating,
    deleting,
  };
}

function ChannelCard({
  channel,
  onEdit,
  onDelete,
  canEdit,
  canDelete,
}: {
  channel: AlertChannelView;
  onEdit: () => void;
  onDelete: (id: string) => Promise<void>;
  canEdit: boolean;
  canDelete: boolean;
}) {
  const color = getDestinationColor(channel.alertDestination);
  const letter = channel.alertDestination.charAt(0).toUpperCase();

  return (
    <IntegrationCard
      title={channel.name}
      subtitle={channel.alertDestination}
      disabled={!canEdit}
      onEdit={onEdit}
      icon={
        <div
          className={cn(
            'h-10 w-10 rounded-lg flex items-center justify-center border shadow-sm text-white font-bold',
            color,
          )}>
          {letter}
        </div>
      }
      footerLeft={
        <div className="flex items-center gap-1.5">
          <div className={cn('h-2 w-2 rounded-full', channel.isActive ? 'bg-status-success' : 'bg-status-neutral')} />
          <span className="text-xs font-medium text-muted-foreground">{channel.isActive ? 'Active' : 'Inactive'}</span>
        </div>
      }
      footerRight={
        <ActionWithDialog
          name={channel.name}
          title="Delete"
          icon={<Trash2 className="h-3.5 w-3.5" />}
          variant="outline"
          disabled={!canDelete}
          onClick={() => onDelete(channel.id)}
        />
      }
    />
  );
}

function AlertNotificationChannels() {
  const { channels, capabilities, save, verifyChannel, saving, verifying, removeChannel } = useAlertChannels();

  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState<AlertChannelView | null>(null);
  const [input, setInput] = useState<AlertChannelInput>(EMPTY_CHANNEL);

  const closeDialog = () => {
    setOpen(false);
    setInput(EMPTY_CHANNEL);
  };

  const openAdd = () => {
    setEditing(null);
    setInput(getInitialInput());
    setOpen(true);
  };

  const openEdit = (c: AlertChannelView) => {
    setEditing(c);
    setInput(getInitialInput(c));
    setOpen(true);
  };

  const handleSave = async () => {
    try {
      await save(editing, input);
      toast.success(`Channel ${editing ? 'updated' : 'created'} successfully!`);
      closeDialog();
    } catch (e: any) {
      toast.error(e.message ?? 'Operation failed.');
    }
  };

  const handleVerify = async () => {
    await verifyChannel(input.alertDestination, input.name ?? '', input.url);
    toast.success('Channel verified successfully!');
  };

  const handleDelete = async (id: string) => {
    try {
      await removeChannel(id);
      toast.success('Channel deleted successfully!');
    } catch (e: any) {
      toast.error(e.message ?? 'Failed to delete channel.');
      throw e;
    }
  };

  return (
    <div className="flex flex-col gap-6">
      <SectionHeader
        icon={<Rss />}
        title="Notification Channels"
        description="Destinations for your alert notifications."
        actions={
          <Button variant="outline" disabled={!capabilities?.canWrite} onClick={openAdd}>
            <Plus className="h-3 w-3" /> Add Channel
          </Button>
        }
      />

      <div className="grid grid-cols-1 md:grid-cols-3 lg:grid-cols-4 gap-4">
        {channels.map((c) => (
          <ChannelCard
            key={c.id}
            channel={c}
            onEdit={() => openEdit(c)}
            onDelete={handleDelete}
            canEdit={c.capabilities?.canWrite ?? capabilities?.canWrite ?? false}
            canDelete={c.capabilities?.canExecute ?? capabilities?.canExecute ?? false}
          />
        ))}

        {channels.length === 0 && (
          <IntegrationAddCard label="Connect New Channel" disabled={!capabilities?.canWrite} onClick={openAdd} />
        )}
      </div>

      <Dialog
        open={open}
        onOpenChange={(value) => {
          if (!value) closeDialog();
        }}>
        <DialogContent className="sm:max-w-137.5" onInteractOutside={(e) => e.preventDefault()}>
          <DialogHeader>
            <DialogTitle icon={CitadelIcons.AlertChannel}>{editing ? 'Edit' : 'Add'} Notification Channel</DialogTitle>
            <DialogDescription>
              {editing ? 'Update your notification channel.' : 'Connect a new service to receive alerts.'}
            </DialogDescription>
          </DialogHeader>

          <div className="space-y-4">
            <div className="grid grid-cols-1 gap-2">
              <Label htmlFor="channel-name">Name</Label>
              <FieldInput
                id="channel-name"
                className="max-w-full"
                placeholder="e.g. Engineering Team Channel"
                value={input.name ?? ''}
                onChange={(v) => setInput({ ...input, name: v })}
              />
            </div>
            <div className="grid grid-cols-1 gap-2">
              <Label>Type</Label>
              <ItemSelector
                className="max-w-full"
                collection={AlertDestination as any}
                value={input.alertDestination}
                onChange={(v) => setInput({ ...input, alertDestination: v })}
              />
            </div>
            <div className="grid grid-cols-1 gap-2">
              <Label htmlFor="channelURL">Channel URL</Label>

              <FieldInput
                id="channelURL"
                type="password"
                className="max-w-full"
                value={input.url}
                placeholder={
                  editing?.alertDestination === input.alertDestination
                    ? 'Leave blank to keep the saved URL'
                    : `${urlFormatHelper[input.alertDestination]?.split('://')[0] ?? 'https'}://...`
                }
                onChange={(v) => setInput({ ...input, url: v })}
              />
              <div className="text-xs text-muted-foreground">
                Format:{' '}
                <span className="font-mono bg-muted p-0.5 rounded break-all">
                  {urlFormatHelper[input.alertDestination] ?? 'url'}
                </span>
              </div>
            </div>

            <div className="flex flex-col items-start gap-2">
              <div className="space-y-0.5">
                <Label htmlFor="is-active">Is Active</Label>
                <div className="text-xs text-muted-foreground">
                  Allow enabled alert rules to send notifications through this channel.
                </div>
              </div>
              <div>
                <FieldSwitch
                  id="is-active"
                  checked={input.isActive}
                  onChange={(v) => setInput({ ...input, isActive: v })}
                />
              </div>
            </div>
          </div>

          <DialogFooter className="flex w-full justify-between items-center sm:justify-between">
            <Button variant="outline" onClick={handleVerify} disabled={verifying || saving || !input.url}>
              Send Test Notification {verifying && <LoaderCircle className="ml-1 h-3.5 w-3.5 animate-spin" />}
            </Button>
            <div className="flex gap-2">
              <Button variant="outline" onClick={closeDialog} disabled={saving || verifying}>
                Cancel
              </Button>
              <Button onClick={handleSave} disabled={saving || verifying}>
                Save {saving && <LoaderCircle className="ml-1 h-3.5 w-3.5 animate-spin" />}
              </Button>
            </div>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}

function AlertRuleToolbar() {
  const { data } = useRead('listAlertRules');
  return <AlertRuleFilters items={data?.data.alertRules ?? EMPTY_ALERT_RULES} />;
}

function AddAlertRuleButton() {
  const navigate = useNavigate();
  const { data } = useRead('listAlertRules');
  const { hasCapability } = useLicenseEntitlements();
  const hasWritePermission = data?.data.capabilities?.canWrite === true;
  const hasAdvancedAlerting = hasCapability(LicenseCapability.AdvancedAlerting);
  const button = (
    <Button
      type="button"
      disabled={!hasWritePermission || !hasAdvancedAlerting}
      onClick={() => navigate('/alert-rules/add')}
      className="inline-flex items-center bg-primary hover:bg-primary/80 rounded-sm text-sm px-2.5 py-2.5">
      <Plus className="h-3 w-3" /> Add Rule
    </Button>
  );

  if (hasAdvancedAlerting) return button;

  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span data-testid="advanced-alerting-license">{button}</span>
      </TooltipTrigger>
      <TooltipContent className="w-72">
        <LicensedFeatureDescription
          requiredLicense="Team"
          descriptionClassName="text-xs leading-4 text-primary-foreground"
          indicatorClassName="border-primary-foreground/30 bg-primary-foreground/10 text-primary-foreground dark:text-primary-foreground">
          Create custom alert rules and advanced conditions.
        </LicensedFeatureDescription>
      </TooltipContent>
    </Tooltip>
  );
}

export const AlertRuleComponents: RequiredComponents = {
  Icon: CitadelIcons.AlertRule,
  Content: ({ items, actions, isLoading }) => (
    <div className="flex flex-col gap-6">
      <AlertRulesTable items={items} actions={actions} isLoading={isLoading} />
      <Separator className="border-b border-dashed" />
      <AlertNotificationChannels />
    </div>
  ),
  DropdownActions: AlertRuleDropdownActions,
  GroupActions: resourceGroupActions('AlertRule', AlertRuleGroupActions),
  header: {
    title: 'Alert Rules',
    subtitle: 'Manage conditions and thresholds.',
    showAdd: false,
    activeFilterParams: ['channel', 'severity'],
    Filters: AlertRuleToolbar,
    Extra: AddAlertRuleButton,
  },
  useData(): ResourceDataHookResult<AlertRuleView> {
    const { data, isLoading, error, refetch, isFetching } = useRead('listAlertRules');
    const capabilities = data?.data.capabilities;
    const items = data?.data.alertRules ?? EMPTY_ALERT_RULES;
    return { error, refetch, isFetching, items, isLoading, capabilities };
  },
  filterItems: filterByNameAndId,
};
