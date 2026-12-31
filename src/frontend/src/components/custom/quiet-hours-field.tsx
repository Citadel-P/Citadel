import { Moon, Pencil, Plus, Trash2 } from 'lucide-react';
import { AlertQuietHour, DayOfWeek } from '@/api/generated/api.types';
import { useState, useMemo } from 'react';
import { SelectField } from '@/components/custom/common';
import { getDefaultTimezone, TimezoneSelectField } from '@/components/custom/timezone-select';

import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import { Textarea } from '@/components/ui/textarea';
import { DataTable } from '@/components/ui/data-table';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';

type QuietHoursFieldProps = {
  quietHours: AlertQuietHour[];
  disabled?: boolean;
  windowLabel: string;
  maxWindows?: number;
  onChange: (value: AlertQuietHour[]) => void;
};

const SCHEDULE_TYPE_OPTIONS = [
  { value: 'Daily', label: 'Daily' },
  { value: 'Weekly', label: 'Weekly' },
];

const DAY_OF_WEEK_OPTIONS = Object.values(DayOfWeek).map((day) => ({
  value: day,
  label: day,
}));

function validateTimeRange({ startTime, endTime }: AlertQuietHour) {
  const validTime = /^([01]\d|2[0-3]):[0-5]\d$/;
  if (!validTime.test(startTime) || !validTime.test(endTime)) return 'Start time and end time must be valid.';
  if (startTime === endTime) return 'Start time must be different from end time.';
  return null;
}

const createDailyDraft = (): AlertQuietHour => ({
  $type: 'Daily',
  name: '',
  startTime: '00:00',
  endTime: '01:00',
  timezone: getDefaultTimezone(),
  description: null,
});

export const QuietHoursField = ({ quietHours, disabled, onChange, windowLabel, maxWindows }: QuietHoursFieldProps) => {
  const [formState, setFormState] = useState<AlertQuietHour>(createDailyDraft);
  const [editing, setEditing] = useState<number | 'new' | null>(null);
  const atLimit = maxWindows !== undefined && quietHours.length >= maxWindows;
  const timeValidationError = validateTimeRange(formState);
  const canSave =
    !disabled &&
    !(editing === 'new' && atLimit) &&
    Boolean(formState.name.trim() && formState.timezone.trim() && !timeValidationError);

  const changeScheduleType = (type: AlertQuietHour['$type']) => {
    if (formState.$type === type) return;
    const { name, startTime, endTime, timezone, description } = formState;
    const fields = { name, startTime, endTime, timezone, description };
    setFormState(
      type === 'Weekly' ? { ...fields, $type: type, dayOfWeek: DayOfWeek.Monday } : { ...fields, $type: type },
    );
  };

  const handleEdit = (entry: AlertQuietHour, index: number) => {
    setFormState({ ...entry, startTime: entry.startTime.slice(0, 5), endTime: entry.endTime.slice(0, 5) });
    setEditing(index);
  };

  const handleSave = () => {
    if (!canSave || editing === null) return;
    const next = [...quietHours];
    next[editing === 'new' ? next.length : editing] = {
      ...formState,
      name: formState.name.trim(),
      timezone: formState.timezone.trim(),
      description: formState.description?.trim() || null,
    };
    onChange(next);
    setEditing(null);
  };

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={disabled || atLimit}
          onClick={() => {
            setFormState(createDailyDraft());
            setEditing('new');
          }}>
          <Plus className="h-3 w-3" /> Add Window
        </Button>
        {maxWindows !== undefined && (
          <span className="text-xs text-muted-foreground">
            {quietHours.length} of {maxWindows} windows
          </span>
        )}
      </div>
      {quietHours.length > 0 && (
        <QuietHoursTable
          quietHours={quietHours}
          disabled={disabled}
          onEdit={handleEdit}
          onDelete={(index) => onChange(quietHours.filter((_, i) => i !== index))}
        />
      )}

      <Dialog
        open={editing !== null}
        onOpenChange={(open) => {
          if (!open) setEditing(null);
        }}>
        <DialogContent className="sm:max-w-170">
          <DialogHeader>
            <DialogTitle icon={Moon}>
              {editing === 'new' ? 'Add' : 'Edit'} {windowLabel}
            </DialogTitle>
            <DialogDescription>
              Choose a daily or weekly time range. An earlier end time means the following day.
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-4">
            <div className="grid grid-cols-1 gap-2">
              <Label htmlFor="window-name">Window Name</Label>
              <Input
                id="window-name"
                value={formState.name}
                placeholder="e.g. Backup db"
                onChange={(event) => setFormState((prev) => ({ ...prev, name: event.target.value }))}
              />
            </div>
            <div className="grid grid-cols-1 gap-2">
              <Label>Schedule Type</Label>
              <SelectField
                value={formState.$type}
                onChange={(value) => changeScheduleType(value as AlertQuietHour['$type'])}
                options={SCHEDULE_TYPE_OPTIONS}
                aria-label="Schedule Type"
                placeholder="Schedule Type"
                allLabel="Schedule Type"
                selectableLabel={false}
              />
            </div>
            {formState.$type === 'Weekly' && (
              <div className="grid grid-cols-1 gap-2">
                <Label>Day of Week</Label>
                <SelectField
                  value={formState.dayOfWeek}
                  onChange={(value) =>
                    setFormState((prev) =>
                      prev.$type === 'Weekly' ? { ...prev, dayOfWeek: value as DayOfWeek } : prev,
                    )
                  }
                  options={DAY_OF_WEEK_OPTIONS}
                  aria-label="Day of Week"
                  placeholder="Day of Week"
                  allLabel="Day of Week"
                  selectableLabel={false}
                />
              </div>
            )}
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <div className="grid grid-cols-1 gap-2">
                <Label htmlFor="window-start">Start Time</Label>
                <Input
                  id="window-start"
                  type="time"
                  value={formState.startTime}
                  onChange={(event) => setFormState((prev) => ({ ...prev, startTime: event.target.value }))}
                />
              </div>
              <div className="grid grid-cols-1 gap-2">
                <Label htmlFor="window-end">End Time</Label>
                <Input
                  id="window-end"
                  type="time"
                  value={formState.endTime}
                  onChange={(event) => setFormState((prev) => ({ ...prev, endTime: event.target.value }))}
                />
              </div>
            </div>
            {timeValidationError && <p className="text-sm text-destructive">{timeValidationError}</p>}
            <div className="grid grid-cols-1 gap-2">
              <Label>Timezone</Label>
              <TimezoneSelectField
                value={formState.timezone}
                onChange={(value) => setFormState((prev) => ({ ...prev, timezone: value }))}
              />
            </div>
            <div className="grid grid-cols-1 gap-2">
              <Label htmlFor="window-description">Description</Label>
              <Textarea
                id="window-description"
                value={formState.description ?? ''}
                className="focus-visible:ring-0"
                onChange={(event) => setFormState((prev) => ({ ...prev, description: event.target.value || null }))}
                rows={3}
              />
            </div>
          </div>
          <DialogFooter>
            <Button variant="outline" onClick={() => setEditing(null)}>
              Cancel
            </Button>
            <Button onClick={handleSave} disabled={!canSave}>
              {editing === 'new' ? 'Save' : 'Update'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
};

type QuietHourRow = {
  id: string;
  index: number;
  quietHour: AlertQuietHour;
};

const QuietHoursTable = ({
  quietHours,
  disabled,
  onEdit,
  onDelete,
}: {
  quietHours: AlertQuietHour[];
  disabled?: boolean;
  onEdit: (entry: AlertQuietHour, index: number) => void;
  onDelete: (index: number) => void;
}) => {
  const rows = useMemo<QuietHourRow[]>(
    () =>
      quietHours.map((entry, index) => ({
        id: `${index}-${entry.name}-${entry.$type}-${entry.startTime}-${entry.endTime}-${entry.timezone}`,
        index,
        quietHour: entry,
      })),
    [quietHours],
  );

  const columns = useMemo<ColumnDef<StockFeatures, QuietHourRow>[]>(
    () => [
      {
        header: 'Name',
        cell: ({ row }) => row.original.quietHour.name,
      },
      {
        header: 'Schedule',
        cell: ({ row }) => {
          const entry = row.original.quietHour;
          const scheduleLabel = entry.$type;
          return entry.$type === 'Weekly' && entry.dayOfWeek ? `${scheduleLabel} - ${entry.dayOfWeek}` : scheduleLabel;
        },
      },
      {
        header: 'Start',
        cell: ({ row }) => row.original.quietHour.startTime?.substring(0, 5),
      },
      {
        header: 'End',
        cell: ({ row }) => row.original.quietHour.endTime?.substring(0, 5),
      },
      {
        header: 'Timezone',
        cell: ({ row }) => row.original.quietHour.timezone,
      },
      {
        header: 'Description',
        cell: ({ row }) => {
          const description = row.original.quietHour.description ?? '-';
          return (
            <div className="max-w-62.5">
              <span className="block truncate" title={description}>
                {description}
              </span>
            </div>
          );
        },
      },
      {
        id: 'actions',
        header: () => <span>Actions</span>,
        cell: ({ row }) => {
          const index = row.original.index;
          return (
            <div className="flex items-center justify-end gap-1">
              <Button
                variant="ghost"
                size="icon"
                disabled={disabled}
                type="button"
                aria-label={`Edit ${row.original.quietHour.name}`}
                onClick={() => onEdit(row.original.quietHour, index)}>
                <Pencil className="size-4 text-muted-foreground" />
              </Button>
              <Button
                variant="ghost"
                size="icon"
                disabled={disabled}
                type="button"
                aria-label={`Remove ${row.original.quietHour.name}`}
                onClick={() => onDelete(index)}>
                <Trash2 className="size-4 text-muted-foreground" />
              </Button>
            </div>
          );
        },
      },
    ],
    [disabled, onDelete, onEdit],
  );

  return <DataTable columns={columns} data={rows} isLoading={false} getRowId={(row) => row.id} />;
};
