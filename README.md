<div align="center">

<img src="src-tauri/icons/icon.png" width="112" alt="QuantDesktop 应用图标" />

# QuantDesktop 2.0

**免费 · 开源 · 零打扰** —— A 股实时行情看盘、市场全景、波段策略复盘与跨端同步工作台

*让看盘更安静一点*

[![GitHub Release](https://img.shields.io/github/v/release/kawing0818/quant-desktop?style=flat-square)](https://github.com/kawing0818/quant-desktop/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Web%20PWA%20%7C%20macOS%20%7C%20Linux-lightgrey?style=flat-square)](#-下载安装)
[![License](https://img.shields.io/badge/license-PolyForm%20Noncommercial-blue?style=flat-square)](#-开源许可)
[![官网](https://img.shields.io/badge/%E5%AE%98%E7%BD%91-kawing0818.github.io-58a6ff?style=flat-square)](https://kawing0818.github.io/quant-desktop/)
[![CI](https://github.com/kawing0818/quant-desktop/actions/workflows/ci.yml/badge.svg)](https://github.com/kawing0818/quant-desktop/actions/workflows/ci.yml)
[![Downloads](https://img.shields.io/github/downloads/kawing0818/quant-desktop/total?style=flat-square)](https://github.com/kawing0818/quant-desktop/releases)

[![下载最新版](https://img.shields.io/badge/%E4%B8%8B%E8%BD%BD%E6%9C%80%E6%96%B0%E7%89%88-v2.0.0-2ea44f?style=for-the-badge)](https://github.com/kawing0818/quant-desktop/releases/latest)
[![加入交流群](https://img.shields.io/badge/%E5%8A%A0%E5%85%A5%E4%BA%A4%E6%B5%81%E7%BE%A4-%E5%BE%AE%E4%BF%A1-07c160?style=for-the-badge)](#-贡献与交流)

<img src="screenshots/main-dark.png" width="880" alt="QuantDesktop 主界面（夜间主题）" />

<sub><b>主界面 · 夜间主题</b> —— 左侧导航栏 · 顶栏指数与市场脉搏 · 自选与图表，一屏尽览</sub>

</div>

---

## 💡 为什么是 QuantDesktop 2.0？

你是否也遇到过：

- 😎 上班想瞄一眼行情，浏览器切来切去太显眼，手机盯盘又和电脑自选不同步
- 💸 付费行情软件年费几百上千，功能臃肿，常用的就那几个
- 📢 看盘工具广告弹窗满天飞，还顺手推销理财产品
- 🐢 装个「专业客户端」动辄几个 G，越用越卡

**QuantDesktop 2.0** 在保持轻量与零打扰的前提下，全面进化为桌面 + 移动端一体化看盘复盘工具：

| | |
|---|---|
| 🆓 **完全免费** | 无需注册官方账号、无广告、无弹窗、不推销理财 |
| 🪶 **极致轻量** | 基于 Tauri 2 + Rust，原生桌面体验，冷启动秒开，后台常驻无感 |
| 📈 **看盘 + 复盘一体** | 实时行情 · 市场全景板块分时 · 多周期 K 线 · 策略引擎 V8 · 2.5 年历史回测 |
| 🪟 **悬浮行情条 2.0** | 盯盘页（持仓 + 策略关注）、悬停双图浮窗、半透明底板、均线与买卖点提醒 |
| 📱 **可选自建云同步 + 手机 PWA** | 可部署私有 `quant-server`，跨设备同步自选/分组/持仓与偏好，手机扫码即看 |
| 🔒 **隐私可控** | 默认全部数据仅存本机 SQLite；开启云同步也仅连接你自己部署的服务器 |

---

## ✨ 2.0 核心亮点

### 1️⃣ 全新图标导航栏与「市场全景」工作台

- **极简三工作区** —— 左侧图标导航栏一键切换 **看盘 / 市场 / 复盘 / 设置**，底部集成云同步状态、深浅主题快切与更新提示
- **顶栏指数与市场脉搏** —— 16 个主流指数候选池自由勾选排序；右侧常驻「市场脉搏」胶囊（综合市况状态、两市成交额与较昨增缩量、涨跌家数）与 `Ctrl+K` 快捷搜股
- **独立市场全景工作台** —— 全市场涨跌分布、预计全天成交额、行业/概念领涨领跌榜，以及**板块涨跌幅分时走势**，可与个股分时图实时联动对照

<img src="screenshots/market-overview.png" width="880" alt="市场涨跌概览与板块排名" />

<sub><b>市场全景</b> —— 涨跌分布 · 两市成交额与预计全天量能 · 行业 / 概念板块排行与分时联动</sub>

### 2️⃣ 策略引擎 V8、2.5 年回测工作台与持仓管理

- **三形态波段强弱雷达（V8）** —— 对自选 A 股与场内 ETF 自动运行近 2.5 年回测，结合板块与大盘强弱因子、样本外验证定置信度，并按市况自适应止盈止损
- **全屏历史回测工作台** —— 支持按自选筛选标的、逐笔查看买卖规则与收益明细，点击任意交易日直接打开**历史分时复盘对照**（叠加大盘线）
- **持仓成本与盘中买卖点提醒** —— 支持录入持仓成本与止盈止损线、跨分组持仓视图；分时图与行情条同步标注持仓盈亏，并在盘中自动高亮新触发的买卖与止损信号

<img src="screenshots/backtest-workbench.png" width="880" alt="2.5 年策略回测与历史分时复盘工作台" />

<sub><b>策略复盘工作台</b> —— 2.5 年波段回测排行 · K 线买卖点标注 · 逐笔交易入场/退出分时复盘</sub>

### 3️⃣ 专业图表：从分时细节到多周期 K 线

- **分时增强** —— 1 分钟分时 + 均价线 + 指数领先指标线 + 大盘/板块叠加对照；对称涨跌幅纵轴自动吸附涨跌停板；可选叠加上下最近两条日线均线（MA5/10/20/30/60/120）
- **量能对比副图** —— 今昨成交比双副图叠加**近 5 日均量虚线**，并附带每小时成交量与盘中预计全天成交额
- **多周期 K 线** —— 日 / 周 / 月 / 1 / 5 / 15 / 30 / 60 分钟自由切换，日 K 盘中跟随实时报价；主图 MA（含 MA30 / MA120）/ BOLL，副图成交量 / MACD，可视区间自动标注高低价与左滑加载历史
- **五档盘口** —— 3 秒静默刷新，附带开 / 高 / 低 / 量 / 额 / 换手率与较昨同期增缩量

<table>
<tr>
<td width="50%">

<img src="screenshots/detail-minute-depth.png" alt="个股分时图与五档盘口" />

<sub><b>分时走势 + 五档盘口</b><br/>支持均价线、大盘对照、最近均线芯片、今昨成交比与五档实时盘口</sub>

</td>
<td width="50%">

<img src="screenshots/detail-kline-sub.png" alt="个股分钟 K 线与副图指标" />

<sub><b>多周期 K 线 + 副图指标</b><br/>主图 MA / BOLL 切换，副图成交量 / MACD 切换，日 K 盘中实时推进</sub>

</td>
</tr>
</table>

<img src="screenshots/index-kline.png" width="880" alt="指数 K 线详情" />

<sub><b>指数详情</b> —— 点击顶栏指数卡片即可展开专属分时（含领先线）与 K 线</sub>

### 4️⃣ 悬浮行情条 2.0 —— 上班族的「余光看盘」

一枚常驻桌面、无边框、不占任务栏的迷你盯盘条，2.0 版本全面升级：

- 🎯 **「盯盘」聚合视图** —— 自动合并持仓与策略关注标的，也可一键切换至「策略分队」或「自选分组」视图
- 📐 **双宽档 + 三档底板** —— 舒适（324px）/ 紧凑（248px）两种宽度；支持**实心 / 半透明（30%–90% 连续可调）/ 全透明**底板
- 📊 **悬停双图浮窗** —— 鼠标悬停标的自动在旁侧弹出**分时 + 日 K 并排浮窗**（支持单/双图切换与按工作区防遮挡）
- 🔔 **排序与盘中警示** —— 支持按默认 / 涨跌 / 量比 / 均线排序；可选开启迷你分时线、较昨增缩量、最近日线均线警示（自定义阈值）与买卖点微标
- ⌨️ **独立快捷键与边界保护** —— 独立于老板键的全局显隐快捷键、位置记忆、多屏边界保护（可关闭以便拖出半隐藏）

<table>
<tr>
<td align="center" width="50%">

<img src="screenshots/ticker-dark.png" alt="悬浮行情条（夜间主题）" />

<sub><b>夜间主题</b></sub>

</td>
<td align="center" width="50%">

<img src="screenshots/ticker-light.png" alt="悬浮行情条（日间主题）" />

<sub><b>日间主题</b></sub>

</td>
</tr>
</table>

### 5️⃣ 自选管理、批量导入与 4 分区精简设置

- **多归属自选分组** —— 同一只股票可同时属于多个分组，各分组顺序独立；支持批量调组、跨分组持仓视图与右键快捷操作
- **Excel / CSV 批量导入** —— 内置模板下载，支持 `.xlsx` / `.xls` / `.csv` 拖入匹配代码或名称，导入结果逐行反馈
- **4 分区设置页** —— 精简整合为 **盯盘显示与行情条 / 外观与通用 / 云同步与手机 PWA / 关于与交流群**，桌面行情条与移动端共用同一套盯盘列表显示开关，改动即时生效并带实时预览

<img src="screenshots/add-stock.png" width="880" alt="添加自选" />

<sub><b>添加自选</b> —— `Ctrl+K` 随时唤起，代码搜索 + 市场标签，覆盖沪深京三市个股、指数与 ETF</sub>

### 6️⃣ 自建云同步与移动端 PWA（`quant-server`）

2.0 新增可选自部署服务端 `server/`，不依赖任何第三方云服务：

- ☁️ **跨设备云同步** —— 同步自选股、多分组与排序、持仓成本与止盈止损、以及跨设备显示偏好；窗口坐标、热键、自启等设备本机项不互相干扰
- 📱 **移动端 PWA** —— 在「设置 → 云同步与手机 PWA」扫码即可在手机浏览器打开并添加到主屏幕，支持行情条、市场全景页、策略信号、持仓维护、分时/K 线详情与左右滑切股
- 🗄 **历史分时归档** —— 服务端盘后自动压缩归档历史 1 分钟分时，为历史回测复盘提供更完整的数据支撑

```bash
# 使用 Docker Compose 快速部署私有 quant-server
npm run build:mobile
cp server/.env.example server/.env   # 配置 JWT_SECRET 等环境变量
docker compose -f server/docker-compose.yml up -d --build
```

---

## 🧠 看不见的功夫

**智能自适应轮询** —— 按交易时段自动调节刷新频率，快慢有度：

| 时段 | 轮询频率 | 说明 |
|------|----------|------|
| 开盘快速探测 | 2 秒 × 3 次 | 确认交易是否活跃 |
| 正常交易 | 2 秒 | 实时跟踪价格变化 |
| 盘前 / 午休 | 5~10 秒 | 适度降频 |
| 连续无变化 | 30 秒 | 自动进入空闲态 |
| 节假日 / 周末 | 30 秒 | 智能休眠 |

- 🔌 **多数据源智能回退** —— 腾讯 / 新浪主备一键切换，板块排名多源回退并优先 IPv4
- 💾 **本地 SQLite 离线缓存** —— WAL 模式持久化行情、日 K 与策略画像，重启即开即看
- 🫥 **静默启动与托盘常驻** —— 默认静默启动进托盘与行情条，支持开机自启与老板键一键隐藏主窗
- 🔄 **自动更新** —— 启动自动检查 GitHub Releases，交易时段智能抑制弹窗不打断盯盘

---

## 📦 下载安装

前往 [GitHub Releases](https://github.com/kawing0818/quant-desktop/releases/latest) 下载最新版：

| 平台 | 分发方式 | 说明 |
|------|----------|------|
| Windows（安装版） | `x64-setup.exe` | NSIS 安装包，支持自动更新（推荐） |
| Windows（便携版） | `x64-portable.zip` | 解压即用，数据保存在程序目录 `data/`，不写注册表 |
| 移动端 PWA | 自建 `quant-server` | 桌面端设置页扫码访问，支持添加到主屏幕 |
| macOS / Linux | 源码构建 | 完整支持跨平台源码编译（`npm run tauri:build`） |

### 三步开始看盘

1. **安装启动** —— 首次运行自动初始化，无需注册账号
2. **添加自选** —— 按 `Ctrl+K` 或点击「搜股 / 加自选」，输入 6 位代码（如 `600519`）搜索添加
3. **开始看盘** —— 主窗口看全景与复盘，行情条常驻桌面角落，有需要还可接入私有 `quant-server` 手机同步看盘

---

## 🏗️ 技术架构

QuantDesktop 2.0 采用 **Cargo Workspace + Tauri 2 + Vue 3** 跨端共享架构：

| 模块 | 技术栈与职责 |
|------|--------------|
| `crates/quant-core` | 桌面端与服务端共享的领域模型、多源行情适配、市场时钟、板块强弱与 V8 策略回测引擎 |
| `src-tauri` | Tauri 2 原生桌面壳、SQLite WAL 存储、自适应轮询调度、多窗口/置顶/热键与云同步客户端 |
| `server` | Axum + SQLite 私有同步服务、行情代理、策略计算 API、历史分时归档与移动端 PWA 静态托管 |
| `src` | Vue 3 · Pinia · Naive UI · klinecharts，驱动主窗口、悬浮行情条、悬停浮窗与移动端 PWA |

---

## 🗺️ 路线图

**✅ 已完成**

- [x] 实时行情 + 16 指数顶栏 + 市场脉搏 + 独立市场全景工作台（含板块分时联动）
- [x] 分时图（均价线 / 领先线 / 大盘叠加 / 今昨成交比 + 5 日均量 / 预计成交额 / 最近均线）与多周期 K 线
- [x] 策略引擎 V8（2.5 年三形态波段雷达回测 + 全屏复盘工作台 + 历史分时对照）
- [x] 持仓成本与止盈止损管理 + 跨分组持仓视图 + 盘中买卖点提醒
- [x] 悬浮行情条 2.0（盯盘页 / 双宽档 / 半透明底板 / 排序 / 悬停双图浮窗 / 均线警示）
- [x] 自建云同步服务 `quant-server` + 移动端 PWA
- [x] 自选分组（多归属 / 批量调组）+ Excel/CSV 批量导入 + 深浅/跟随系统主题 + 老板键 + 自动更新

**📋 规划中**

- [ ] 港股 / 美股实时行情与策略扩展
- [ ] 自定义价格 / 涨跌幅预警通知

---

## ❓ 常见问题

**Q：行情数据从哪里来？策略信号能直接作为投资依据吗？**

行情数据来自公开网络接口，多源互为备份。策略回测与盘中信号仅基于历史量价规则统计，仅供个人复盘研究参考，不构成任何投资建议。

**Q：真的完全免费吗？**

个人使用完全免费。项目基于 [PolyForm Noncommercial License 1.0.0](LICENSE) 非商业开源许可 —— 可自由使用、学习和修改，商业使用需获得授权。

**Q：需要注册账号吗？会收集我的数据吗？**

桌面端默认无需任何账号，所有自选、持仓与设置只存在本地 SQLite 数据库，无任何统计埋点。仅当你主动连接自己部署的 `quant-server` 时，数据才会同步至你自己的服务器。详见[隐私说明](docs/privacy.html)。

---

## 🤝 贡献与交流

- **Bug 反馈 / 功能建议**：欢迎提交 [Issue](https://github.com/kawing0818/quant-desktop/issues)
- **参与开发**：欢迎提交 PR —— 前端（`vue-tsc` + `vitest`）与 Rust 全工作区（`cargo test --workspace`）均有自动化测试与架构不变量守卫
- **更新日志**：[CHANGELOG.md](CHANGELOG.md)
- **用户交流群**：

<p align="center">
  <img src="public/qrcode.png" width="200" alt="微信用户交流群二维码" />
  <br/>
  <sub>扫码加入用户交流群</sub>
</p>

---

## ⭐ Star History

[![Star History Chart](https://api.star-history.com/svg?repos=kawing0818/quant-desktop&type=Date)](https://star-history.com/#kawing0818/quant-desktop&Date)

---

## 📄 开源许可

本项目基于 [PolyForm Noncommercial License 1.0.0](LICENSE) 开源：

- ✅ 个人使用、学习、修改、分发 —— 免费
- ❌ 商业使用 —— 需获得授权

---

<div align="center">

**如果 QuantDesktop 对你有用，欢迎点一个 ⭐ Star —— 这是持续开发的动力！**

QuantDesktop v2.0.0 · 让看盘更安静一点

</div>
