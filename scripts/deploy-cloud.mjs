#!/usr/bin/env node
// 升级云端 quant-server（与 pre-push 的本地打包并列，不挡住 git push）：
//   1. 本地构建手机端 dist-mobile
//   2. 打包源码 + 静态资源，上传到云端
//   3. 云端增量编译、替换二进制、重启 systemd，健康检查失败则回滚
//
// 跳过：SKIP_CLOUD_DEPLOY=1 git push
// 覆盖目标：QUANT_DEPLOY_HOST / QUANT_DEPLOY_USER / QUANT_DEPLOY_DIR / QUANT_DEPLOY_KEY

import { spawn, spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const __dirname = dirname(fileURLToPath(import.meta.url));
const root = resolve(__dirname, '..');
const pauseOnError = process.argv.includes('--pause-on-error');

const host = process.env.QUANT_DEPLOY_HOST || '8.155.18.79';
const user = process.env.QUANT_DEPLOY_USER || 'root';
const deployDir = process.env.QUANT_DEPLOY_DIR || '/opt/quant-server';
const keyPath = process.env.QUANT_DEPLOY_KEY || join(homedir(), '.ssh', 'quant-deploy');
const target = `${user}@${host}`;

const sshOpts = [
  '-i',
  keyPath,
  '-o',
  'BatchMode=yes',
  '-o',
  'IdentitiesOnly=yes',
  '-o',
  'StrictHostKeyChecking=accept-new',
  '-o',
  'ConnectTimeout=20',
];

function run(command, args, opts = {}) {
  return new Promise((res, rej) => {
    const child = spawn(command, args, {
      cwd: root,
      stdio: 'inherit',
      windowsHide: false,
      ...opts,
    });
    child.on('error', rej);
    child.on('exit', (code) => {
      if (code === 0) res();
      else rej(new Error(`${command} ${args.join(' ')} exited with ${code}`));
    });
  });
}

function runStdin(command, args, stdin) {
  return new Promise((res, rej) => {
    const child = spawn(command, args, {
      cwd: root,
      stdio: ['pipe', 'inherit', 'inherit'],
      windowsHide: false,
    });
    child.on('error', rej);
    child.on('exit', (code) => {
      if (code === 0) res();
      else rej(new Error(`${command} exited with ${code}`));
    });
    child.stdin.write(stdin);
    child.stdin.end();
  });
}

async function waitForEnter() {
  const rl = createInterface({ input: process.stdin, output: process.stdout });
  await new Promise((res) => rl.question('\n按回车键关闭窗口...', () => res()));
  rl.close();
}

/**
 * 打包用的 tar。
 *
 * Git 自带的 GNU tar 会把 `C:\...` 里的盘符当成远程主机
 * （`Cannot connect to C: resolve failed`），并且还要另找 MSYS 的 gzip。
 * Windows 自带的 bsdtar 内置压缩、把盘符当本地路径，优先用它。
 */
function resolveTarBin() {
  if (process.platform === 'win32') {
    const systemTar = join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'tar.exe');
    if (existsSync(systemTar)) return systemTar;
  }
  return 'tar';
}

const tarBin = resolveTarBin();
// 只有退回到 GNU tar 时才需要：告诉它 -f 后面的盘符是本地文件。
const tarLocalFlags = tarBin === 'tar' && process.platform === 'win32' ? ['--force-local'] : [];

function assertDeployTarget() {
  if (!/^[A-Za-z0-9._-]+$/.test(host) || !/^[A-Za-z0-9._-]+$/.test(user)) {
    throw new Error(`非法的部署主机或用户：${target}`);
  }
  if (!/^\/[A-Za-z0-9._/-]+$/.test(deployDir)) {
    throw new Error(`非法的部署目录：${deployDir}`);
  }
  if (!existsSync(keyPath)) {
    throw new Error(`未找到部署密钥：${keyPath}`);
  }
}

async function main() {
  const t0 = Date.now();
  assertDeployTarget();

  console.log('[deploy] 1/3 构建手机端 ...');
  await run('npx', ['vite', 'build', '--config', 'vite.mobile.config.ts'], { shell: true });
  const mobileHtml = resolve(root, 'dist-mobile', 'mobile.html');
  if (!existsSync(mobileHtml)) {
    throw new Error(`未找到手机端产物：${mobileHtml}`);
  }
  if (!existsSync(resolve(root, 'Cargo.lock'))) {
    throw new Error('未找到 Cargo.lock，云端无法按锁定版本编译');
  }

  console.log('[deploy] 2/3 打包并上传源码与 dist-mobile ...');
  const archive = join(tmpdir(), 'quant-deploy.tgz');
  await run(tarBin, [
    ...tarLocalFlags,
    '-czf',
    archive,
    '-C',
    root,
    '--exclude',
    'server/.env',
    '--exclude',
    'server/data',
    '--exclude',
    'server/target',
    '--exclude',
    'crates/quant-core/target',
    'Cargo.toml',
    'Cargo.lock',
    'crates',
    'server',
    'dist-mobile',
  ]);
  const listing = spawnSync(tarBin, [...tarLocalFlags, '-tf', archive], {
    encoding: 'utf8',
    windowsHide: true,
  });
  if (listing.status !== 0) {
    throw new Error(`无法读取部署包：${listing.stderr || listing.stdout}`);
  }
  const names = listing.stdout || '';
  if (names.includes('\\')) {
    throw new Error('部署包内路径含反斜杠，云端无法解包');
  }
  for (const required of ['Cargo.toml', 'Cargo.lock', 'crates/quant-core/', 'server/src/', 'dist-mobile/mobile.html']) {
    if (!names.includes(required)) {
      throw new Error(`部署包缺少 ${required}`);
    }
  }

  await run('scp', [...sshOpts, archive, `${target}:/tmp/quant-deploy.tgz`]);

  console.log(`[deploy] 3/3 云端编译并重启 ${target}:${deployDir} ...`);
  const remote = readFileSync(join(__dirname, 'deploy-cloud-remote.sh'), 'utf8').replace(/\r\n/g, '\n');
  await runStdin('ssh', [...sshOpts, target, 'bash', '-s', '--', deployDir], remote);

  const secs = ((Date.now() - t0) / 1000).toFixed(1);
  console.log(`[deploy] 完成（总耗时 ${secs}s）`);
  if (pauseOnError) {
    await new Promise((r) => setTimeout(r, 2000));
  }
}

main().catch(async (err) => {
  console.error(`\n[deploy] 失败: ${err.message}`);
  if (pauseOnError) {
    await waitForEnter();
  }
  process.exit(1);
});
