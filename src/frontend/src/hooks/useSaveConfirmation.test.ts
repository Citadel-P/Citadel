import { act, renderHook } from '@testing-library/react';
import { useSaveConfirmation } from './useSaveConfirmation';

it('shows each successful save for three seconds and cancels the previous timer on a new edit', () => {
  vi.useFakeTimers();
  try {
    const { result } = renderHook(useSaveConfirmation);
    const setSaved = result.current[1];
    expect(result.current[0]).toBe(false);
    act(() => setSaved(true));
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(result.current[0]).toBe(true);
    act(() => setSaved(false));
    expect(result.current[0]).toBe(false);
    act(() => setSaved(true));
    act(() => {
      vi.advanceTimersByTime(2999);
    });
    expect(result.current[0]).toBe(true);
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(result.current[0]).toBe(false);
  } finally {
    vi.useRealTimers();
  }
});
