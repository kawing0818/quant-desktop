# CLAUDE.md

仅记录自动化检查抓不到、踩过会再踩的工程原则与运行时铁律。目录结构、类型定义与默认值以源码为准；静态/跨端不变量由 [src/repoInvariants.spec.ts](src/repoInvariants.spec.ts)、`src-tauri/src/lib.rs::repo_invariants` 与 [scripts/site-assets.mjs](scripts/site-assets.mjs) 强制把关。

## 验证命令

```bash
npx vue-tsc --noEmit                                                    # 前端类型检查
npm test                                                                # Vitest（含 repoInvariants 架构守卫）
cargo test --workspace                                                  # Rust 全工作区（quant-core + src-tauri + server）
cargo check --manifest-path src-tauri/Cargo.toml --features store --tests  # Store 独立编译宇宙
npm run site:assets                                                     # 改官网或 screenshots/ 时必跑
```

生产构建需签名变量 `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（`node scripts/build.mjs` 自动探测本地代理）。

## 协作与测试边界

- **Git 提交**：提交信息禁止出现 `Claude` 字眼（含 `Co-Authored-By: Claude` 等工具署名）。
- **Vitest 边界**：只 mock `@tauri-apps/api/*`，使用真实 Pinia/store；需要 DOM 仅在文件头加 `// @vitest-environment happy-dom`，不改全局环境。
- **测试范围**：组件内不可测的纯逻辑抽到 `src/utils/`；不强补 Vue 组件渲染（无 `@vue/test-utils`）、DOM 拖拽或纯视觉测试。

## 跨平台窗口、主题与启动铁律

- **Linux 启动后端**：原生 Wayland 无置顶协议，已调研结论见 [src-tauri/src/linux_backend.rs](src-tauri/src/linux_backend.rs) 模块注释，勿重复调研；保留 `run()` 首句 re-exec 及 `GDK_BACKEND=x11,wayland` 候选列表（单写 `x11` 在缺 `XAUTHORITY` 时会直接退出）。
- **单点窗口助手**：行情条显隐/改尺寸/位置边界、主窗恢复、主题设置统一走 [src-tauri/src/lib.rs](src-tauri/src/lib.rs) 与 [src-tauri/src/window_bounds.rs](src-tauri/src/window_bounds.rs) 的单点 helper，托盘与设置页禁止各写一份：
  - 行情条显示须严格按 `show → always_on_top/skip_taskbar → WS_EX_TOOLWINDOW（清 WS_EX_APPWINDOW）→ 还原位置` 顺序（顺序反了会在 Explorer 重启后回任务栏）。
  - 行情条改高须「先清 min/max → 改尺寸 → 钉回 min==max」（防 GTK 钉死旧高度或 Mutter 出现缩放手柄）。
  - 主窗恢复须 `show → unminimize`，托盘左键须同时判 `is_minimized()`。
  - `set_app_theme` 接模式（`system`/`dark`/`light`）：Win/macOS 的 `system` 传 `None`；Linux 例外，须先读 portal 再 `set_theme(Some(...))`（传 `None` 会强制浅色并闪白）；前端切 `themeMode` 须先同步原生层再重读 `matchMedia`。
- **启动路径禁止串行网络等待**：`detect_and_set_proxy` 须并发、单端口超时 ≤150ms，在 `main.show()` 之后且先于 `Scheduler::spawn`；共享行情 HTTP client 须惰性初始化且 `.no_proxy()`，适配器构造期不得初始化它。

## 状态、持久化与金融数据红线

- **跨窗口设置同步**：`setSetting` 写库并广播 `settings-changed`；接收窗口用 `applyRemoteSetting` 就地更新，**严禁回写库或重广播**（防死循环）。所有设置派生值必须为 `settings.value` 上的 `computed`；布尔 wire format 只用 `"0"/"1"`；云同步白名单须在 [src-tauri/src/sync.rs](src-tauri/src/sync.rs) 与 [src/stores/sync.ts](src/stores/sync.ts) 双端同步。
- **自选与 SQLite**：自选写操作一律「一次 IPC + 重拉快照」，不做乐观更新（仅 `setTickerEnabled` 例外）。`db/mod.rs` 持锁函数内部须调用 `*_conn` 无锁助手（`Mutex` 不可重入）。缺键触发逻辑的内部键（如 `groups_migrated`、`ticker_plate_mode`）故意不进 `DEFAULT_SETTINGS`。
- **全局热键**：变更须先 `unregister_all()`，注册失败与落库失败均回滚旧键。
- **行情数据口径**：涨跌额保持 4 位精度不截到分（兼容 ETF/LOF/可转债 0.001 最小变动价位）；市场概览 `turnover_delta` 须同源同时刻对比，缺失给 `null` 不给 `0`；新增指数须在腾讯与新浪双源实测；行业榜先合并同名再截断，概念榜保留名字规则过滤。
- **依赖与 Store 发版**：突破 [src/repoInvariants.spec.ts](src/repoInvariants.spec.ts) 中的 Tauri 插件版本钉子须单独提 PR 并复测三端窗口行为。MSIX 打包后须回读 `resources.pri` dump 确认包含 `AlternateForm-UNPLATED/LIGHTUNPLATED`（`makepri` 空索引也返回 0）。

## 官网

`website/` 为独立零构建静态站，详见 [website/CLAUDE.md](website/CLAUDE.md)。
