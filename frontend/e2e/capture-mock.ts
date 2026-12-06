import type { CaptureState } from '../src/app/models';

/**
 * Recording off, as `/api/capture` answers when no window is open. Every screen
 * polls it and takes the answer as a whole state, so a mock answering it
 * empty is a server recall does not have.
 */
export const captureOff = {
  running: false,
  until: null,
  held: false,
  desiredRunning: false,
  desiredUntil: null,
  desiredHeld: false,
  settled: true,
  micReachable: true,
  stateToken: 'x',
} satisfies CaptureState;
