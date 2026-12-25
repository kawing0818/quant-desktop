# website/ — 官网

独立零构建静态站（不进 Vite、无 npm 依赖），部署在 <https://kawing0818.github.io/quant-desktop/>。静态引用、顶栏/页脚 `chrome` 一致性、调色板同步、禁 webfont、JSON-LD/OG 校验与 `public/` 防污染均由 `scripts/site-assets.mjs` 自动拦截。

## 命令

- 改完任何页面必跑 `npm run site:assets`（与 CI `pages.yml` 同一条）。
- 仅换截图或改 `scripts/og-card.html` 时手动跑 `npm run site:images`（依赖本机 Chrome，`CHROME_PATH` 可覆盖），并将生成的 `screenshots/*.webp`、`website/og-cover.png` 与图标提交进仓库。

## 自动化抓不到的人工红线

- **跨仓与文案联动**：`robots.txt` 与 `llms.txt` 不在本仓库，唯一一份在 [Leaderxin/leaderxin.github.io](https://github.com/Leaderxin/leaderxin.github.io)。改核心文案或功能清单时，同步核对 `<title>`、`meta description`、OG/Twitter、JSON-LD（`description`/`featureList`/`FAQPage`）与外仓 `llms.txt`。
- **素材与页面契约**：截图只存仓库根 `screenshots/`，挪位须在同一提交更新 `README.md`；`scripts/og-card.html` 嵌日间图（深色缩略图看不清）；`docs/privacy.html` 是 Microsoft Store 登记路径，不可删。
- **可访问性与交互**：禁用 JS 时页面须完整可读；`--text-3` 仅作装饰与非文本图形，正文灰用 `--text-2`；主按钮深色保持 `--on-accent` 深字、浅色 hover 变深；Hero 轮播不自动播放、方向键仅在聚焦 `.carousel` 时接管、触摸滑动不调 `preventDefault`。
- **发布排查**：Actions 成功但线上内容未变时，查 `gh api repos/{owner}/{repo}/pages/builds/latest` 的 commit 与 `build_type`（须为 `workflow`，历史 `legacy` 构建会盖掉 Actions 部署）。
