<script setup lang="ts">
// 账号同步：登录/注册自建同步服务器、云端快照同步、冲突解决与手机行情条扫码入口。
import { computed, onMounted, ref, watch } from 'vue';
import { storeToRefs } from 'pinia';
import { NSwitch } from 'naive-ui';
import QRCode from 'qrcode';
import {
  Check,
  CircleAlert,
  CloudDownload,
  CloudUpload,
  Copy,
  LogOut,
  RefreshCw,
  Smartphone,
} from '@lucide/vue';
import { useSyncStore } from '@/stores/sync';
import SettingsRow from './SettingsRow.vue';
import SegmentedControl from './SegmentedControl.vue';

const syncStore = useSyncStore();
const {
  loggedIn,
  serverUrl,
  username,
  version,
  autoSync,
  lastSyncAt,
  syncing,
  error: syncError,
  lastMessage,
  conflict,
} = storeToRefs(syncStore);

const authMode = ref<'login' | 'register'>('login');
const authModeOptions = [
  { value: 'login' as const, label: '登录' },
  { value: 'register' as const, label: '注册新账号' },
];

const serverUrlInput = ref('');
const usernameInput = ref('');
const passwordInput = ref('');
const localError = ref<string | null>(null);
const copied = ref(false);
const qrSvg = ref('');

const normalizedServerUrl = computed(() =>
  serverUrl.value.trim().replace(/\/+$/, ''),
);

const mobileUrl = computed(() => {
  const base = normalizedServerUrl.value;
  if (!base) return '';
  return `${base}/?server=${encodeURIComponent(base)}`;
});

watch(
  mobileUrl,
  async (url) => {
    if (!url) {
      qrSvg.value = '';
      return;
    }
    try {
      qrSvg.value = await QRCode.toString(url, {
        type: 'svg',
        margin: 1,
        width: 148,
        color: {
          dark: '#111827',
          light: '#ffffff',
        },
      });
    } catch (e) {
      console.error('[sync] Failed to generate QR SVG:', e);
      qrSvg.value = '';
    }
  },
  { immediate: true },
);

onMounted(async () => {
  await syncStore.fetchStatus();
  if (syncStore.serverUrl && !serverUrlInput.value) {
    serverUrlInput.value = syncStore.serverUrl;
  }
});

async function handleSubmit() {
  localError.value = null;
  const url = serverUrlInput.value.trim();
  const user = usernameInput.value.trim();
  const pwd = passwordInput.value;

  if (!url) {
    localError.value = '请输入同步服务器地址';
    return;
  }
  if (!/^https?:\/\//i.test(url)) {
    localError.value = '服务器地址必须以 http:// 或 https:// 开头';
    return;
  }
  if (user.length < 2) {
    localError.value = '用户名至少需要 2 个字符';
    return;
  }
  if (pwd.length < 6) {
    localError.value = '密码至少需要 6 个字符';
    return;
  }

  const res =
    authMode.value === 'login'
      ? await syncStore.login(url, user, pwd)
      : await syncStore.register(url, user, pwd);

  if (res) {
    passwordInput.value = '';
  }
}

async function copyMobileUrl() {
  if (!mobileUrl.value) return;
  try {
    await navigator.clipboard.writeText(mobileUrl.value);
    copied.value = true;
    setTimeout(() => {
      copied.value = false;
    }, 1800);
  } catch (e) {
    console.error('[sync] Failed to copy URL:', e);
  }
}

function handleSetAutoSync(enabled: boolean) {
  void syncStore.setAutoSync(enabled);
}

function handleSyncNow() {
  void syncStore.syncNow();
}

function handlePullOverwrite() {
  void syncStore.pullOverwrite();
}

function handlePushOverwrite() {
  void syncStore.pushOverwrite();
}

function handleLogout() {
  void syncStore.logout();
}
</script>

<template>
  <section class="panel">
    <p class="panel-hint">
      连接自建 QuantDesktop 同步服务器，在多台电脑与手机行情条之间同步自选股、分组与显示偏好。
    </p>

    <!-- 未登录：登录 / 注册卡片 -->
    <div v-if="!loggedIn">
      <div class="card">
        <div class="card-head">
          <h3>连接同步服务器</h3>
          <SegmentedControl
            v-model="authMode"
            :options="authModeOptions"
            label="账号操作模式"
          />
        </div>
        <form class="card-body" @submit.prevent="handleSubmit">
          <SettingsRow
            title="服务器地址"
            description="自建同步服务的完整地址，支持 http:// 或 https://"
          >
            <input
              v-model="serverUrlInput"
              class="sync-input"
              type="url"
              placeholder="https://quant.example.com"
              autocomplete="url"
              :disabled="syncing"
            />
          </SettingsRow>

          <SettingsRow
            title="用户名"
            description="2–32 个字符，多设备使用同一账号即可同步"
          >
            <input
              v-model="usernameInput"
              class="sync-input"
              type="text"
              placeholder="请输入用户名"
              autocomplete="username"
              :disabled="syncing"
            />
          </SettingsRow>

          <SettingsRow
            title="密码"
            description="6–128 个字符，服务端使用 Argon2 加密存储"
          >
            <input
              v-model="passwordInput"
              class="sync-input"
              type="password"
              placeholder="请输入密码"
              :autocomplete="authMode === 'login' ? 'current-password' : 'new-password'"
              :disabled="syncing"
            />
          </SettingsRow>

          <div class="sync-form-actions">
            <button
              class="btn btn-primary"
              type="submit"
              :disabled="syncing"
            >
              {{
                syncing
                  ? '正在连接…'
                  : authMode === 'login'
                    ? '登录并同步'
                    : '注册并上传本机数据'
              }}
            </button>
          </div>
        </form>
      </div>

      <div v-if="localError || syncError" class="note">
        <CircleAlert :size="14" aria-hidden="true" />
        <span>{{ localError || syncError }}</span>
      </div>
    </div>

    <!-- 已登录：状态卡片 + 冲突处理 + 手机端扫码 -->
    <div v-else>
      <div class="card">
        <div class="card-head">
          <h3>账号与同步状态</h3>
          <span class="meta">版本 v{{ version }}</span>
        </div>
        <div class="card-body">
          <SettingsRow
            title="当前账号"
            :description="serverUrl"
          >
            <span class="sync-account-badge">{{ username }}</span>
          </SettingsRow>

          <SettingsRow
            title="同步状态"
            :description="lastMessage || '修改自选股或跨设备设置后自动同步至云端'"
          >
            <span class="sync-time">{{ lastSyncAt || '尚未同步' }}</span>
          </SettingsRow>

          <SettingsRow
            title="自动同步"
            description="开启后在启动时自动拉取云端更新，本地修改自选股或跨设备设置后 3 秒自动上传"
          >
            <NSwitch
              size="small"
              :value="autoSync"
              aria-label="自动同步"
              @update:value="handleSetAutoSync"
            />
          </SettingsRow>

          <div class="sync-actions">
            <button
              class="btn btn-primary"
              type="button"
              :disabled="syncing"
              @click="handleSyncNow"
            >
              <RefreshCw :size="14" :class="{ spin: syncing }" aria-hidden="true" />
              {{ syncing ? '同步中…' : '立即同步' }}
            </button>

            <button
              class="btn btn-ghost"
              type="button"
              :disabled="syncing"
              @click="handlePullOverwrite"
            >
              <CloudDownload :size="14" aria-hidden="true" />
              从云端覆盖本机
            </button>

            <button
              class="btn btn-ghost"
              type="button"
              :disabled="syncing"
              @click="handlePushOverwrite"
            >
              <CloudUpload :size="14" aria-hidden="true" />
              以本机覆盖云端
            </button>

            <button
              class="btn btn-ghost sync-logout-btn"
              type="button"
              :disabled="syncing"
              @click="handleLogout"
            >
              <LogOut :size="14" aria-hidden="true" />
              退出登录
            </button>
          </div>
        </div>
      </div>

      <!-- 版本冲突解决提示 -->
      <div v-if="conflict" class="card conflict-card">
        <div class="card-head">
          <h3 class="conflict-title">
            <CircleAlert :size="15" aria-hidden="true" />
            检测到云端版本冲突
          </h3>
          <span class="meta">
            本机 v{{ conflict.localVersion }} / 云端 v{{ conflict.remoteVersion }}
          </span>
        </div>
        <div class="card-body">
          <p class="conflict-desc">
            另一台设备已更新云端数据{{
              conflict.remoteUpdatedAt ? `（更新于 ${conflict.remoteUpdatedAt}）` : ''
            }}。为避免覆盖他人修改，请选择保留哪一侧的配置：
          </p>
          <div class="conflict-actions">
            <button
              class="btn btn-primary"
              type="button"
              :disabled="syncing"
              @click="handlePullOverwrite"
            >
              以云端为准
            </button>
            <button
              class="btn btn-ghost"
              type="button"
              :disabled="syncing"
              @click="handlePushOverwrite"
            >
              以本机为准
            </button>
          </div>
        </div>
      </div>

      <div v-if="syncError" class="note">
        <CircleAlert :size="14" aria-hidden="true" />
        <span>{{ syncError }}</span>
      </div>

      <!-- 手机行情条扫码入口 -->
      <div class="card">
        <div class="card-head">
          <h3 class="mobile-head-title">
            <Smartphone :size="15" aria-hidden="true" />
            手机行情条访问
          </h3>
          <span class="meta">PWA</span>
        </div>
        <div class="card-body">
          <div class="mobile-access">
            <div
              v-if="qrSvg"
              class="qr-box"
              aria-label="手机行情条二维码"
              v-html="qrSvg"
            />
            <div class="mobile-info">
              <p class="mobile-guide">
                手机浏览器扫码登录同账号即可查看行情条，支持添加到主屏幕作为 PWA 使用。
              </p>
              <div class="mobile-url-row">
                <code class="mobile-url">{{ mobileUrl }}</code>
                <button
                  class="btn btn-ghost copy-btn"
                  type="button"
                  @click="copyMobileUrl"
                >
                  <Check v-if="copied" :size="14" aria-hidden="true" />
                  <Copy v-else :size="14" aria-hidden="true" />
                  {{ copied ? '已复制' : '复制链接' }}
                </button>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- 同步范围说明 -->
    <div class="card">
      <div class="card-head">
        <h3>同步范围说明</h3>
      </div>
      <p class="card-foot">
        <strong>会同步：</strong>自选股列表、多分组与组内排序、行情条播报范围与轮播顺序，以及主题、涨跌配色、指数区、自选列、行情条外观与分时图偏好。<br />
        <strong>仅保留在本机：</strong>窗口位置与大小、行情条坐标与显隐状态、开机自启、静默启动、老板键与行情条全局快捷键。
      </p>
    </div>
  </section>
</template>

<style scoped>
.sync-input {
  width: 280px;
  height: 28px;
  padding: 0 10px;
  border: 1px solid var(--color-border-1);
  border-radius: var(--radius-sm);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-family: var(--font-sans);
  font-size: var(--text-sm);
  outline: none;
  transition: border-color var(--transition-fast), box-shadow var(--transition-fast);
}
.sync-input:focus {
  border-color: var(--color-accent);
  box-shadow: 0 0 0 2px var(--color-accent-dim);
}
.sync-input::placeholder {
  color: var(--color-text-tertiary);
}
.sync-input:disabled {
  opacity: 0.6;
}

.sync-form-actions {
  display: flex;
  justify-content: flex-end;
  padding: var(--space-3) 0 var(--space-1);
  border-top: 1px solid var(--color-border-0);
}

.btn-primary {
  border: 1px solid transparent;
  background: var(--color-accent);
  color: #ffffff;
  gap: 6px;
}
.btn-primary:hover:not(:disabled) {
  filter: brightness(1.08);
}
.btn-primary:disabled,
.btn-ghost:disabled {
  opacity: 0.55;
  cursor: not-allowed;
}

.sync-account-badge {
  display: inline-flex;
  align-items: center;
  padding: 2px 10px;
  border-radius: var(--radius-sm);
  background: var(--color-accent-dim);
  color: var(--color-accent);
  font-size: var(--text-sm);
  font-weight: var(--font-weight-medium);
}

.sync-time {
  font-family: var(--font-mono);
  font-size: var(--text-xs);
  color: var(--color-text-secondary);
}

.sync-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-3) 0 var(--space-1);
  border-top: 1px solid var(--color-border-0);
}
.sync-actions .btn {
  gap: 6px;
}
.sync-logout-btn {
  margin-left: auto;
  color: var(--color-error);
}
.sync-logout-btn:hover:not(:disabled) {
  border-color: var(--color-error);
  color: var(--color-error);
}

.conflict-card {
  border-color: var(--color-warning-border);
}
.conflict-title {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  color: var(--color-warning);
}
.conflict-desc {
  margin: var(--space-2) 0 var(--space-3);
  font-size: var(--text-sm);
  line-height: 1.6;
  color: var(--color-text-secondary);
}
.conflict-actions {
  display: flex;
  gap: var(--space-2);
  padding-bottom: var(--space-1);
}

.mobile-head-title {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}
.mobile-access {
  display: flex;
  align-items: center;
  gap: var(--space-4);
  padding: var(--space-2) 0;
}
.qr-box {
  flex-shrink: 0;
  width: 156px;
  height: 156px;
  padding: 4px;
  border-radius: var(--radius-md);
  background: #ffffff;
  border: 1px solid var(--color-border-0);
  display: flex;
  align-items: center;
  justify-content: center;
}
.qr-box :deep(svg) {
  display: block;
  width: 148px;
  height: 148px;
}
.mobile-info {
  flex: 1;
  min-width: 0;
}
.mobile-guide {
  margin: 0 0 var(--space-3);
  font-size: var(--text-sm);
  line-height: 1.6;
  color: var(--color-text-secondary);
}
.mobile-url-row {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}
.mobile-url {
  flex: 1;
  min-width: 0;
  padding: 5px 10px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--color-border-0);
  background: var(--color-surface-0);
  color: var(--color-text-primary);
  font-family: var(--font-mono);
  font-size: var(--text-xs);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.copy-btn {
  flex-shrink: 0;
  gap: 5px;
}

.spin {
  animation: sync-spin 0.9s linear infinite;
}
@keyframes sync-spin {
  from {
    transform: rotate(0deg);
  }
  to {
    transform: rotate(360deg);
  }
}
</style>
