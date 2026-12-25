<script setup lang="ts">
// 外观与通用：界面主题、涨跌配色、数据源、启动与快捷键、顶栏指数。
import { computed, watch } from 'vue';
import { NSwitch, NSelect } from 'naive-ui';
import { ChevronLeft, ChevronRight, CircleAlert, Monitor, Moon, Sun, X } from '@lucide/vue';
import { useSettingsStore } from '@/stores/settings';
import { nearestTopNPreset, SECTOR_TOP_N_PRESETS } from '@/utils/prefs';
import { moveByStep } from '@/utils/dragSort';
import SettingsRow from './SettingsRow.vue';
import SegmentedControl from './SegmentedControl.vue';
import HotkeyInput from './HotkeyInput.vue';

const settings = useSettingsStore();

const themeOptions = [
  { value: 'system' as const, label: '跟随系统', icon: Monitor },
  { value: 'dark' as const, label: '暗色', icon: Moon },
  { value: 'light' as const, label: '亮色', icon: Sun },
];

const colorSchemeOptions = [
  { value: 'cn' as const, label: '红涨绿跌（A股）' },
  { value: 'us' as const, label: '绿涨红跌（欧美）' },
];

const dsOptions = computed(() =>
  settings.datasources.map(([id, name]) => ({ value: id, label: name })),
);

const sectorTopOptions = SECTOR_TOP_N_PRESETS.map((n) => ({ value: n, label: `${n} 条` }));

watch(
  [() => settings.loaded, () => settings.sectorTopN],
  ([loaded, n]) => {
    if (!loaded) return;
    if (!SECTOR_TOP_N_PRESETS.includes(n)) void settings.setSectorTopN(nearestTopNPreset(n));
  },
  { immediate: true },
);

// ── 顶栏指数配置 ──
interface IndexEntry {
  code: string;
  name: string;
}

const poolByCode = computed(() => {
  const m = new Map<string, IndexEntry>();
  settings.indexPool.forEach(([code, name]) => m.set(code, { code, name }));
  return m;
});

const activeIndices = computed<IndexEntry[]>(() =>
  settings.indexCodes.map((code) => poolByCode.value.get(code) ?? { code, name: code }),
);

const availableIndices = computed<IndexEntry[]>(() =>
  settings.indexPool
    .map(([code, name]) => ({ code, name }))
    .filter((e) => !settings.indexCodes.includes(e.code)),
);

function addIndex(code: string) {
  void settings.setIndexCodes([...settings.indexCodes, code]);
}

function removeIndex(code: string) {
  if (settings.indexCodes.length <= 1) return;
  void settings.setIndexCodes(settings.indexCodes.filter((c) => c !== code));
}

function moveIndex(index: number, direction: -1 | 1) {
  const next = moveByStep(settings.indexCodes, index, direction);
  if (!next) return;
  void settings.setIndexCodes(next);
}
</script>

<template>
  <section class="panel">
    <p class="panel-hint">界面主题、涨跌配色、数据源与系统启动偏好。</p>

    <!-- Card 1: 外观与配色 -->
    <div class="card">
      <div class="card-head">
        <h3>外观与配色</h3>
      </div>
      <div class="card-body">
        <SettingsRow
          title="界面主题"
          description="跟随系统自动切换深浅外观，主窗口与行情条同步生效"
        >
          <SegmentedControl
            :model-value="settings.themeMode"
            :options="themeOptions"
            label="界面主题"
            @update:model-value="settings.setThemeMode"
          />
        </SettingsRow>

        <SettingsRow
          title="涨跌配色"
          description="表格、K 线、分时与三端行情同步生效"
        >
          <SegmentedControl
            :model-value="settings.colorScheme"
            :options="colorSchemeOptions"
            label="涨跌配色"
            @update:model-value="settings.setColorScheme"
          />
        </SettingsRow>
      </div>
    </div>

    <!-- Card 2: 系统与行情 -->
    <div class="card">
      <div class="card-head">
        <h3>系统与行情</h3>
      </div>
      <div class="card-body">
        <SettingsRow title="行情数据源" description="主备源实时切换，行情异常时可手动更换">
          <NSelect
            size="small"
            style="width: 132px"
            :value="settings.activeDatasource"
            :options="dsOptions"
            :input-props="{ 'aria-label': '行情数据源' }"
            @update:value="settings.switchDatasource"
          />
        </SettingsRow>

        <SettingsRow title="开机自启" description="登录 Windows 后自动启动 QuantDesktop">
          <NSwitch
            size="small"
            :value="settings.autoLaunch"
            aria-label="开机自启"
            @update:value="settings.toggleAutoLaunch()"
          />
        </SettingsRow>

        <SettingsRow title="静默启动" description="启动后直接驻留系统托盘与行情条，不打扰桌面">
          <NSwitch
            size="small"
            :value="settings.silentStart"
            aria-label="静默启动"
            @update:value="settings.setSilentStart"
          />
        </SettingsRow>

        <SettingsRow title="老板键" description="全局快捷键一键隐藏主窗口，托盘或行情条可恢复">
          <HotkeyInput
            :model-value="settings.bossKey"
            label="老板键"
            @update:value="settings.setBossKey($event)"
          />
        </SettingsRow>

        <SettingsRow title="板块榜单条数" description="市场全景页行业与概念领涨/领跌榜各显示前 N 条">
          <SegmentedControl
            :model-value="settings.sectorTopN"
            :options="sectorTopOptions"
            label="板块榜单条数"
            small
            @update:model-value="settings.setSectorTopN($event)"
          />
        </SettingsRow>
      </div>
    </div>

    <!-- Card 3: 顶栏指数配置 -->
    <div class="card">
      <div class="card-head">
        <h3>顶栏指数配置</h3>
        <span class="meta">已选 {{ activeIndices.length }} / {{ settings.indexPool.length }}</span>
      </div>
      <div class="idx-active-wrap">
        <span
          v-for="(item, idx) in activeIndices"
          :key="item.code"
          class="idx-active-chip"
        >
          <button
            v-if="idx > 0"
            type="button"
            class="idx-step-btn"
            :aria-label="`将 ${item.name} 左移`"
            title="左移"
            @click="moveIndex(idx, -1)"
          >
            <ChevronLeft :size="11" aria-hidden="true" />
          </button>
          <span class="idx-chip-label">{{ item.name }}</span>
          <button
            v-if="idx < activeIndices.length - 1"
            type="button"
            class="idx-step-btn"
            :aria-label="`将 ${item.name} 右移`"
            title="右移"
            @click="moveIndex(idx, 1)"
          >
            <ChevronRight :size="11" aria-hidden="true" />
          </button>
          <button
            v-if="activeIndices.length > 1"
            type="button"
            class="idx-rm-btn"
            :aria-label="`移除 ${item.name}`"
            title="移除"
            @click="removeIndex(item.code)"
          >
            <X :size="11" aria-hidden="true" />
          </button>
        </span>
      </div>
      <template v-if="availableIndices.length > 0">
        <div class="idx-sub-label">点击添加至顶栏</div>
        <div class="chips">
          <button
            v-for="e in availableIndices"
            :key="e.code"
            class="chip"
            type="button"
            @click="addIndex(e.code)"
          >＋ {{ e.name }}</button>
        </div>
      </template>
      <p v-else class="card-foot">全部主流指数均已显示在顶栏。</p>
    </div>

    <div v-if="settings.bossKeyError" class="note">
      <CircleAlert :size="12" aria-hidden="true" />
      <span>{{ settings.bossKeyError }}，原快捷键保持不变。</span>
    </div>
  </section>
</template>

<style scoped>
.idx-active-wrap {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  padding: 8px 0 10px;
}

.idx-active-chip {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  height: 27px;
  padding: 0 7px 0 9px;
  border-radius: 7px;
  border: 1px solid color-mix(in srgb, var(--color-accent) 32%, transparent);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: 12px;
  font-weight: var(--font-weight-semibold);
}

.idx-chip-label {
  line-height: 1;
}

.idx-step-btn,
.idx-rm-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 16px;
  height: 16px;
  padding: 0;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--color-accent);
  opacity: 0.7;
  cursor: pointer;
  transition: opacity var(--transition-fast), background var(--transition-fast);
}

.idx-step-btn:hover,
.idx-rm-btn:hover {
  opacity: 1;
  background: color-mix(in srgb, var(--color-accent) 18%, transparent);
}

.idx-sub-label {
  padding-top: 6px;
  border-top: 1px solid var(--color-border-0);
  font-size: 11.5px;
  color: var(--color-text-tertiary);
}
</style>
