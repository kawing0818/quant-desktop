#!/usr/bin/env node
// Local fast rebuild helper for Windows dev machine:
//   1. Type-check & build frontend in parallel (keeps running app alive if build fails)
//   2. Compile standalone exe via Cargo's fast `local` profile (no LTO, incremental,
//      256 codegen-units, bundled lld-link when available) while current app keeps running
//   3. Stop running quant-desktop.exe, replace target\release\quant-desktop.exe, relaunch

import { spawn, spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createInterface } from 'node:readline';

const __dirname = dirname(fileURLToPath(import.meta.url));
const root = resolve(__dirname, '..');
const manifestPath = resolve(root, 'src-tauri', 'Cargo.toml');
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

/** 通过 cargo metadata 探测真实的 target 目录（兼容 Cargo workspace 根目录 target/ 与独立 crate）。 */
function resolveTargetDir() {
  const r = spawnSync(
    'cargo',
    ['metadata', '--manifest-path', manifestPath, '--no-deps', '--format-version', '1'],
    { cwd: root, env, encoding: 'utf8', windowsHide: true },
  );
  if (r.status === 0 && r.stdout) {
    try {
      const meta = JSON.parse(r.stdout);
      if (meta.target_directory) return resolve(meta.target_directory);
    } catch {
      // fall through
    }
  }
  return resolve(root, 'target');
}

const targetDir = resolveTargetDir();
const localExePath = resolve(targetDir, 'local', 'quant-desktop.exe');
const releaseExePath = resolve(targetDir, 'release', 'quant-desktop.exe');
const legacyReleaseExePath = resolve(root, 'src-tauri', 'target', 'release', 'quant-desktop.exe');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function runAsync(command, args, opts = {}) {
  return new Promise((res, rej) => {
    const child = spawn(command, args, {
      cwd: root,
      env,
      stdio: 'inherit',
      ...opts,
    });
    child.on('error', rej);
    child.on('exit', (code) => {
      if (code === 0) res();
      else rej(new Error(`${command} ${args.join(' ')} exited with ${code}`));
    });
  });
}

/** 探测 Rust 工具链自带的 rust-lld.exe（rustc 传 `-flavor link` 时需指向 rust-lld，比 MSVC link.exe 快数倍）。 */
function detectLldLinker() {
  if (process.platform !== 'win32') return null;
  if (env.CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER) return null;
  const r = spawnSync('rustc', ['--print', 'sysroot'], {
    env,
    encoding: 'utf8',
    windowsHide: true,
  });
  if (r.status !== 0) return null;
  const sysroot = (r.stdout || '').trim();
  if (!sysroot) return null;
  const candidate = join(
    sysroot,
    'lib',
    'rustlib',
    'x86_64-pc-windows-msvc',
    'bin',
    'rust-lld.exe',
  );
  return existsSync(candidate) ? candidate : null;
}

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
      await sleep(250);
      return;
    }
    await sleep(150);
  }
  throw new Error('无法在 5 秒内关闭 quant-desktop.exe，请手动从托盘退出后重试');
}

function startApp(targetPath) {
  if (!existsSync(targetPath)) {
    throw new Error(`未找到编译产物：${targetPath}`);
  }
  console.log(`[rebuild] 正在启动 ${targetPath} ...`);
  const child = spawn(targetPath, [], {
    cwd: dirname(targetPath),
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

  // 1. 并行跑 vue-tsc 类型检查 + vite 生产打包，省去串行等待
  console.log('[rebuild] 1/3 构建前端 (vue-tsc + vite build 并行) ...');
  const tFe = Date.now();
  await Promise.all([
    runAsync('npx', ['vue-tsc', '--noEmit'], { shell: true }),
    runAsync('npx', ['vite', 'build'], { shell: true }),
  ]);
  console.log(`[rebuild] 前端完成（${((Date.now() - tFe) / 1000).toFixed(1)}s）`);

  // 2. 用 local profile 编译到 target\local\quant-desktop.exe，编译期间旧程序不中断
  const lld = detectLldLinker();
  const cargoEnv = { ...env };
  if (lld) {
    cargoEnv.CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = lld;
    console.log('[rebuild] 2/3 编译 Rust (profile=local, linker=rust-lld) ...');
  } else {
    console.log('[rebuild] 2/3 编译 Rust (profile=local) ...');
  }
  const tBe = Date.now();
  await runAsync(
    'cargo',
    [
      'build',
      '--manifest-path',
      manifestPath,
      '--profile',
      'local',
      '--features',
      'tauri/custom-protocol',
    ],
    { env: cargoEnv, shell: false },
  );
  console.log(`[rebuild] Rust 完成（${((Date.now() - tBe) / 1000).toFixed(1)}s）`);

  // 3. 编译全部成功后再停旧进程、覆盖 target\release\quant-desktop.exe 并秒启
  if (!existsSync(localExePath)) {
    throw new Error(`未找到编译产物：${localExePath}`);
  }
  console.log('[rebuild] 3/3 替换并重启 quant-desktop.exe ...');
  await stopApp();
  mkdirSync(dirname(releaseExePath), { recursive: true });
  copyFileSync(localExePath, releaseExePath);
  if (
    legacyReleaseExePath.toLowerCase() !== releaseExePath.toLowerCase() &&
    existsSync(legacyReleaseExePath)
  ) {
    copyFileSync(localExePath, legacyReleaseExePath);
    console.log(`[rebuild] 已同步更新旧路径：${legacyReleaseExePath}`);
  }
  startApp(releaseExePath);

  const secs = ((Date.now() - t0) / 1000).toFixed(1);
  console.log(`[rebuild] 完成（总耗时 ${secs}s）`);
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
