// src/tickerDetail.ts — independent Vue app for the ticker hover chart popover
// 必须在业务组件之前引入：日志桥要赶在应用模块图求值之前装好。
import './bootstrapLog';
import { createApp } from 'vue';
import { createPinia } from 'pinia';
import { getCurrentWindow } from '@tauri-apps/api/window';
import TickerDetailApp from './components/ticker/TickerDetailApp.vue';
import './assets/styles/variables.css';
import './assets/styles/primitives.css';
import './assets/styles/dark.css';
import './assets/styles/buttons.css';

document.addEventListener('contextmenu', (e) => e.preventDefault());

const app = createApp(TickerDetailApp);
app.use(createPinia());
app.mount('#app');

getCurrentWindow()
  .setSkipTaskbar(true)
  .catch((e) => console.warn('[ticker-detail] setSkipTaskbar failed:', e));
