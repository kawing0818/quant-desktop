import { defineConfig, type Plugin } from 'vite';
import vue from '@vitejs/plugin-vue';
import { fileURLToPath, URL } from 'url';
import { copyFileSync, existsSync } from 'fs';
import { resolve } from 'path';

/**
 * Copies `dist-mobile/mobile.html` to `dist-mobile/index.html` after build so
 * `tower_http::services::ServeDir` can serve the mobile PWA directly at `/`
 * while still supporting `/mobile.html`.
 */
function emitIndexHtmlPlugin(): Plugin {
  let outDir = 'dist-mobile';
  return {
    name: 'emit-mobile-index-html',
    configResolved(config) {
      outDir = config.build.outDir;
    },
    closeBundle() {
      const src = resolve(outDir, 'mobile.html');
      const dest = resolve(outDir, 'index.html');
      if (existsSync(src)) {
        copyFileSync(src, dest);
      }
    },
  };
}

export default defineConfig({
  base: './',
  plugins: [vue(), emitIndexHtmlPlugin()],
  resolve: {
    alias: [
      {
        find: '@tauri-apps/api/core',
        replacement: fileURLToPath(new URL('./src/mobile/tauriCoreBridge.ts', import.meta.url)),
      },
      {
        find: '@/stores/settings',
        replacement: fileURLToPath(new URL('./src/mobile/mobileSettingsStore.ts', import.meta.url)),
      },
      {
        find: '@',
        replacement: fileURLToPath(new URL('./src', import.meta.url)),
      },
    ],
  },
  server: {
    port: 3001,
    host: '0.0.0.0',
  },
  build: {
    outDir: 'dist-mobile',
    emptyOutDir: true,
    rollupOptions: {
      input: {
        mobile: fileURLToPath(new URL('./mobile.html', import.meta.url)),
      },
    },
  },
});
