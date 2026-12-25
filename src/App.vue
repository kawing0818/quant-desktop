<script setup lang="ts">
import { onMounted, onUnmounted, ref, computed, onErrorCaptured } from 'vue';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { NConfigProvider, darkTheme, lightTheme, NMessageProvider, NNotificationProvider } from 'naive-ui';
import { buildNaiveThemeOverrides } from '@/utils/naiveTheme';
import { useSettingsStore } from '@/stores/settings';
import { useWatchlistStore } from '@/stores/watchlist';
import { useQuoteStore } from '@/stores/quote';
import { useStrategyStore } from '@/stores/strategy';
import { useUpdaterStore } from '@/stores/updater';
import { useSyncStore } from '@/stores/sync';
import AppLayout from '@/components/layout/AppLayout.vue';
import UpdateDialog from '@/components/updater/UpdateDialog.vue';
import { useUpdateCheck } from '@/composables/useUpdateCheck';

const settings = useSettingsStore();
const watchlist = useWatchlistStore();
const quote = useQuoteStore();
const strategy = useStrategyStore();
const sync = useSyncStore();
// Initialize updater event listeners early so backend events during
// startup are not missed (Pinia stores are lazy-initialized).
useUpdaterStore().initListeners();
// Composables must be called at setup top-level (not inside lifecycle
// hooks) per Vue 3 convention — ensures hooks are registered correctly
// even if the component is activated/deactivated by <KeepAlive>.
const { performStartupCheck } = useUpdateCheck();

const initError = ref<string | null>(null);
const initReady = ref(false);
const appError = ref<string | null>(null);

// 全局错误边界 — 捕获子组件中的未处理错误，防止静默崩溃
onErrorCaptured((err, instance, info) => {
  const componentName = instance?.$?.type?.__name
    || (instance?.$ as any)?.type?.name
    || 'Unknown';
  const msg = `[${componentName}] ${String(err).slice(0, 200)}`;
  console.error('[App] onErrorCaptured:', msg, info);

  if (!appError.value) {
    appError.value = `界面错误: ${msg}`;
  }
  // 阻止错误继续传播到浏览器控制台
  return false;
});

/**
 * naive-ui 主题覆盖 —— 只映射语义色（主色/信息/错误/边框/文字），**不碰表面色**。
 *
 * cardColor / modalColor / popoverColor 有意保持 naive-ui 默认：弹窗、右键
 * 菜单、卡片和自选表的底色维持默认的中性灰/白观感，是用户 2026-09 的明确
 * 选择 —— 设置页提交(905baa4)曾把它们统一覆盖成 surface-3，看过之后被否。
 *
 * ⚠ NDataTable 的 tdColor/thColor 默认派生自 cardColor（darkTheme 默认
 * neutralCard = rgb(24,24,28)，与页面 #0d1117 近融，正是自选表一直以来的
 * 旧观感）。以后若要再覆盖 cardColor，必须同时给 DataTable 单独覆盖，否则
 * 整张自选表会跟着浮层一起换底色 —— 905baa4 的回归就是这么来的。
 *
 * 色值在这里是字面量而不是 var()：naive-ui 的主题覆盖在 JS 里做颜色运算
 * （derive 出 hover/pressed），CSS 变量在它那里只是不透明字符串，塞进去算不出来。
 * 现有代码里的 primaryColor 已经是这个写法，保持一致。
 */
const themeOverrides = computed(() => buildNaiveThemeOverrides(settings.theme === 'dark'));

let unlistenTickerVis: UnlistenFn | null = null;
let unlistenSettings: UnlistenFn | null = null;
let unlistenWatchlist: UnlistenFn | null = null;
let unlistenAutoSync: UnlistenFn | null = null;

onMounted(async () => {
  try {
    await settings.fetchSettings();
    // 涨跌配色必须在首屏渲染前落到 <html> 上，否则会先按默认的红涨绿跌画一帧，
    // 选绿涨红跌的用户能看到明显闪变。
    // 主题不用在这里应用：fetchSettings 一填好设置表，`<html data-theme>` 与窗口
    // 标题栏就跟着走了（见 stores/settings.ts 的三条 watch）。
    settings.applyColorScheme(settings.colorScheme);
    await watchlist.fetchWatchlist();
    await quote.startListening();
    void strategy.startListening({ full: true });
    unlistenTickerVis = await listen<boolean>('ticker-visibility-changed', (event) => {
      settings.applyRemoteSetting('ticker_visible', event.payload ? '1' : '0');
    });
    // 同步来自其他窗口（如行情条详情浮窗里的分时最近均线开关）的设置变更；
    // applyRemoteSetting 同值早退、不写库不重播，收到主窗口自己的广播也是安全 no-op。
    unlistenSettings = await listen<{ key: string; value: string }>('settings-changed', (event) => {
      settings.applyRemoteSetting(event.payload.key, event.payload.value);
    });
    // 同步来自行情条原生右键菜单（置顶/移除自选）的列表变更
    unlistenWatchlist = await listen('watchlist-changed', () => {
      void watchlist.fetchWatchlist();
    });
    // 行情条/悬停浮窗本身不持有云同步登录态，由主窗口集中防抖触发自动推送
    unlistenAutoSync = await listen('request-auto-sync', () => {
      sync.scheduleAutoPush();
    });
    initReady.value = true;

    // Startup update check (non-blocking, gated by trading session)
    performStartupCheck();

    // Startup cloud sync check (non-blocking)
    void sync.fetchStatus().then(() => {
      if (sync.loggedIn && sync.autoSync) {
        void sync.syncNow();
      }
    });
  } catch (e) {
    initError.value = `应用启动失败: ${String(e).slice(0, 200)}`;
    console.error('[App] init failed:', e);
  }
});

onUnmounted(() => {
  unlistenTickerVis?.();
  unlistenTickerVis = null;
  unlistenSettings?.();
  unlistenSettings = null;
  unlistenWatchlist?.();
  unlistenWatchlist = null;
  unlistenAutoSync?.();
  unlistenAutoSync = null;
  quote.stopListening();
  strategy.stopListening();
});

function handleRetry() {
  initError.value = null;
  location.reload();
}
</script>

<template>
  <NConfigProvider :theme="settings.theme === 'dark' ? darkTheme : lightTheme" :theme-overrides="themeOverrides">
    <NMessageProvider>
      <NNotificationProvider placement="bottom-right" :max="3">
        <!-- 自选分组的删除确认是自建的 NModal 卡片（见 DeleteGroupDialog.vue），
             不再依赖 NDialogProvider；消息与可撤销通知走这里。 -->
        <AppLayout
          :init-error="initError"
          :init-ready="initReady"
          :quote-error="quote.error"
          :app-error="appError"
          @retry="handleRetry"
          @dismiss-app-error="appError = null"
        />
      </NNotificationProvider>
    </NMessageProvider>
    <UpdateDialog />
  </NConfigProvider>
</template>
