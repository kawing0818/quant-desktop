#!/usr/bin/env node
// Local release rebuild helper for Windows dev machine:
//   1. Build frontend first (keeps currently running app alive if TS/Vite fails)
//   2. Close running quant-desktop.exe so target\release\quant-desktop.exe is unlocked
//   3. Compile standalone release exe (skipping NSIS/MSI bundling & updater signing)
//   4. Relaunch src-tauri\target\release\quant-desktop.exe detached

import { spawn, spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createInterface } from 'node:readline';

const __dirname = dirname(fileURLToPath(import.meta.url));
const root = resolve(__dirname, '..');
const exePath = resolve(root, 'src-tauri', 'target', 'release', 'quant-desktop.exe');
const tauriCli = resolve(root, 'node_modules', '@tauri-apps', 'cli', 'tauri.js');
const pauseOnError = process.argv.includes('--pause-on-error');

const env = { ...process.env };
const cargoBin = join(homedir(), '.cargo', 'bin');
if (existsSync(cargoBin)) {
  const pathKey = Object.keys(env).find((k) => k.toLowerCase() === 'path') || 'PATH';
  const sep = process.platform === 'win32' ? ';' : ':';
  if (!(env[pathKey] || '').toLowerCase().includes(cargoBin.toLowerCase())) {
    env[pathKey] = `${cargoBin}${sep}${env[pathKey] || ''}`;
  }
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function isAppRunning() {
  const r = spawnSync('tasklist', ['/FI', 'IMAGENAME eq quant-desktop.exe', '/NH'], {
    encoding: 'utf8',
    windowsHide: true,
  });
  return (r.stdout || '').toLowerCase().includes('quant-desktop.exe');
}

async function stopApp() {
  if (!isAppRunning()) {
    console.log('[rebuild] 当前未检测到运行中的 quant-desktop.exe');
    return;
  }
  console.log('[rebuild] 正在关闭运行中的 quant-desktop.exe ...');
  spawnSync('taskkill', ['/IM', 'quant-desktop.exe', '/F'], {
    stdio: 'ignore',
    windowsHide: true,
  });
  const deadline = Date.now() + 5000;
  while (Date.now() < deadline) {
    if (!isAppRunning()) {
      await sleep(300);
      return;
    }
    await sleep(200);
  }
  throw new Error('无法在 5 秒内关闭 quant-desktop.exe，请手动从托盘退出后重试');
}

function startApp() {
  if (!existsSync(exePath)) {
    throw new Error(`未找到编译产物：${exePath}`);
  }
  console.log(`[rebuild] 正在启动 ${exePath} ...`);
  const child = spawn(exePath, [], {
    cwd: dirname(exePath),
    detached: true,
    stdio: 'ignore',
    windowsHide: false,
  });
  child.unref();
}

async function waitForEnter() {
  const rl = createInterface({ input: process.stdin, output: process.stdout });
  await new Promise((res) => rl.question('\n按回车键关闭窗口...', () => res()));
  rl.close();
}

async function main() {
  const t0 = Date.now();

  console.log('[rebuild] 1/3 构建前端 (npm run build) ...');
  const fe = spawnSync('npm', ['run', 'build'], {
    cwd: root,
    env,
    stdio: 'inherit',
    shell: true,
  });
  if (fe.status !== 0) {
    throw new Error(`前端构建失败 (exit ${fe.status})，未关闭正在运行的程序`);
  }

  console.log('[rebuild] 2/3 关闭旧程序并编译 release exe ...');
  await stopApp();

  const overrideConfig = JSON.stringify({
    build: { beforeBuildCommand: '' },
    bundle: { createUpdaterArtifacts: false },
  });
  const be = spawnSync(
    process.execPath,
    [tauriCli, 'build', '--no-bundle', '--no-sign', '--config', overrideConfig],
    {
      cwd: root,
      env,
      stdio: 'inherit',
      shell: false,
    }
  );
  if (be.status !== 0) {
    throw new Error(`Rust 编译失败 (exit ${be.status})`);
  }

  console.log('[rebuild] 3/3 启动新版本 ...');
  startApp();

  const secs = ((Date.now() - t0) / 1000).toFixed(1);
  console.log(`[rebuild] 完成（耗时 ${secs}s）`);
  if (pauseOnError) {
    await sleep(1500);
  }
}

main().catch(async (err) => {
  console.error(`\n[rebuild] 失败: ${err.message}`);
  if (pauseOnError) {
    await waitForEnter();
  }
  process.exit(1);
});
