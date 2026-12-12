export interface VisibilityPollerOptions {
  intervalMs: number;
  onTick: () => Promise<void> | void;
  doc?: Document;
}

export interface VisibilityPoller {
  start: () => void;
  stop: () => void;
  setIntervalMs: (ms: number) => void;
  triggerNow: () => void;
  isRunning: () => boolean;
}

const MIN_INTERVAL_MS = 1000;

/**
 * Visibility-aware polling loop:
 * - Pauses timer when `document.visibilityState === 'hidden'` (phone locked / tab backgrounded).
 * - Immediately fires `onTick` and resumes scheduling when returning to `'visible'`.
 * - Prevents overlapping in-flight ticks.
 */
export function createVisibilityPoller(options: VisibilityPollerOptions): VisibilityPoller {
  const doc = options.doc ?? (typeof document !== 'undefined' ? document : undefined);
  let intervalMs = Math.max(MIN_INTERVAL_MS, options.intervalMs);
  let running = false;
  let inFlight = false;
  let timer: ReturnType<typeof setTimeout> | null = null;

  function clearTimer(): void {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
  }

  function isHidden(): boolean {
    return doc ? doc.visibilityState === 'hidden' : false;
  }

  function scheduleNext(): void {
    clearTimer();
    if (!running || isHidden()) return;
    timer = setTimeout(() => {
      timer = null;
      void runTick();
    }, intervalMs);
  }

  async function runTick(): Promise<void> {
    if (!running || isHidden() || inFlight) return;
    inFlight = true;
    clearTimer();
    try {
      await options.onTick();
    } finally {
      inFlight = false;
      if (running && !isHidden()) {
        scheduleNext();
      }
    }
  }

  function handleVisibilityChange(): void {
    if (!running) return;
    if (isHidden()) {
      clearTimer();
    } else {
      void runTick();
    }
  }

  return {
    start() {
      if (running) return;
      running = true;
      doc?.addEventListener('visibilitychange', handleVisibilityChange);
      if (!isHidden()) {
        void runTick();
      }
    },
    stop() {
      if (!running) return;
      running = false;
      clearTimer();
      doc?.removeEventListener('visibilitychange', handleVisibilityChange);
    },
    setIntervalMs(ms: number) {
      const next = Math.max(MIN_INTERVAL_MS, Math.round(ms));
      if (next === intervalMs) return;
      intervalMs = next;
      if (running && !isHidden() && !inFlight) {
        scheduleNext();
      }
    },
    triggerNow() {
      if (!running) return;
      void runTick();
    },
    isRunning() {
      return running;
    },
  };
}
