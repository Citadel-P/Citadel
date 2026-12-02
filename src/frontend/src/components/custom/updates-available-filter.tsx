import { SwitchFilter } from '@/features/tags/components';
import { useSearchParams } from 'react-router';

const UPDATE_FILTER_KEY = 'updates';
const UPDATE_FILTER_VALUE = 'available';

export const useUpdatesAvailableFilter = () => {
  const [searchParams, setSearchParams] = useSearchParams();
  const updatesAvailableOnly = searchParams.get(UPDATE_FILTER_KEY) === UPDATE_FILTER_VALUE;

  const setUpdatesAvailableOnly = (enabled: boolean) => {
    setSearchParams((current) => {
      const next = new URLSearchParams(current);
      if (enabled) {
        next.set(UPDATE_FILTER_KEY, UPDATE_FILTER_VALUE);
        next.delete('overview');
      } else {
        next.delete(UPDATE_FILTER_KEY);
      }
      return next;
    });
  };

  return { updatesAvailableOnly, setUpdatesAvailableOnly };
};

export const UpdatesAvailableFilter = () => {
  const { updatesAvailableOnly, setUpdatesAvailableOnly } = useUpdatesAvailableFilter();

  return (
    <SwitchFilter
      id="updates-available-only"
      label="Updates available"
      checked={updatesAvailableOnly}
      onCheckedChange={setUpdatesAvailableOnly}
      className="bg-transparent shadow-none"
    />
  );
};
