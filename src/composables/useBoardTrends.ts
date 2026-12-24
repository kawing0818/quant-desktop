import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useBoardPolling, type BoardSource } from './useBoardPolling';

export const desktopBoards: BoardSource = {
  fetch: (stock, refresh, pin) => invoke('get_board_trends', { stock: stock ?? null, refresh, pin }),
  subscribe: reload => listen('board-pool-updated', reload).catch(() => undefined),
};

export function useBoardTrends(target: () => string | undefined) {
  return useBoardPolling(target, desktopBoards);
}
