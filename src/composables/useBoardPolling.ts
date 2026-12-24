import { onScopeDispose, ref, shallowRef, watch } from 'vue';
import type { Snapshot } from '@/utils/boardTrends';

export interface BoardSource {
  fetch(stock: string | undefined, refresh: boolean, pin?: [string, boolean], signal?: AbortSignal): Promise<Snapshot>;
  subscribe?(reload: () => void): Promise<(() => void) | undefined>;
}

export class UnsupportedBoards extends Error {}

export function useBoardPolling(target: () => string | undefined, source: BoardSource) {
  const data = shallowRef<Snapshot>();
  const busy = ref(false);
  const error = ref('');
  const unsupported = ref(false);
  let controller: AbortController | undefined;
  let generation = 0;
  let timer: ReturnType<typeof setTimeout>;
  let pending = false;
  let disposed = false;

  async function load(refresh = false, pin?: [string, boolean]) {
    clearTimeout(timer);
    const stock = target();
    if (unsupported.value || disposed || stock === undefined || document.hidden) return;
    if (busy.value) { pending = true; return; }
    const id = ++generation;
    busy.value = true;
    try {
      controller = !refresh && !pin ? new AbortController() : undefined;
      const result = await source.fetch(stock || undefined, refresh, pin, controller?.signal);
      if (id !== generation) return;
      data.value = result;
      error.value = '';
    } catch (e) {
      if (id !== generation) return;
      if (e instanceof UnsupportedBoards) { unsupported.value = true; return; }
      error.value = '板块走势更新失败，请重试';
      console.warn('[board trends]', e);
    } finally {
      if (id === generation) {
        busy.value = false;
        const delay = pending ? 0 : data.value?.active === false ? 120000 : 30000;
        pending = false;
        if (!unsupported.value && !document.hidden) timer = setTimeout(() => void load(), delay);
      }
    }
  }

  const reload = () => void load();
  const unsubscribe = source.subscribe?.(reload);
  function visibilityChanged() {
    if (!document.hidden) return reload();
    clearTimeout(timer);
    if (controller) {
      generation++;
      controller.abort();
      busy.value = pending = false;
    }
  }
  document.addEventListener('visibilitychange', visibilityChanged);
  watch(target, () => {
    controller?.abort();
    generation++;
    busy.value = pending = false;
    data.value = undefined;
    error.value = '';
    clearTimeout(timer);
    timer = setTimeout(reload, 100);
  }, { immediate: true, flush: 'sync' });
  onScopeDispose(() => {
    disposed = true;
    controller?.abort();
    generation++;
    clearTimeout(timer);
    document.removeEventListener('visibilitychange', visibilityChanged);
    void unsubscribe?.then(stop => stop?.());
  });
  return { data, busy, error, load, unsupported };
}
