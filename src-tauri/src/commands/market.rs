use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use crate::datasource::board_strength::StockBoardClient;
use crate::datasource::board_trends::{BoardTrends, Pool, Snapshot};
use crate::db::{keys, Database};
use crate::datasource::leading::IndexLeadingClient;
use crate::datasource::market::MarketOverviewClient;
use crate::datasource::market_clock::MarketSession;
use crate::domain::{BenchmarkIntradayCurve, MarketOverview, MarketSummary};

/// 轻量汇总缓存有效期：主窗口拉完完整概览后，行情条在这段时间内复用结果，
/// 不重复打同一批 HTTP 接口。
const SUMMARY_CACHE_TTL: Duration = Duration::from_secs(15);

/// 市场概览的建议轮询间隔(秒),按时段由 `market_clock` 给出。
///
/// 前端用它决定下一次刷新的排期。为什么不全靠 `market-session-changed` 事件:
/// 该事件只在时段**切换**时推送,应用启动时不会补发,所以需要这个命令做初始种子。
#[tauri::command]
pub fn get_overview_interval() -> u64 {
    MarketSession::current().overview_interval()
}

/// 市场概览聚合:总成交额 + 涨跌家数 + 行业/概念板块排名。
///
/// 四块数据来源独立(新浪成交额 + 东财涨跌家数 + 东财行业/概念板块),
/// 任一失败只降级对应字段,面板整体不因单一数据源失败而消失。
///
/// `top_n` 由设置页配置(默认 5)。这里再夹一次区间而不是直接透传:
/// IPC 参数来自前端,不能假设它已经被界面校验过。
fn log_overview_err(section: &str, err: &crate::domain::AppError) {
    let (key, label) = match section {
        "turnover" => ("market.turnover", "成交额获取失败,降级为 0"),
        "breadth" => ("market.breadth", "涨跌家数获取失败,降级为 0"),
        "industry" => ("market.industry", "行业板块获取失败,降级为空"),
        "concept" => ("market.concept", "概念板块获取失败,降级为空"),
        _ => ("market.other", "市场概览子项获取失败"),
    };
    crate::logging::warn_throttled(key, || format!("[market] {}: {}", label, err));
}

#[tauri::command]
pub async fn get_market_overview(
    app: AppHandle,
    direction: String,
    top_n: Option<usize>,
    client: State<'_, Arc<MarketOverviewClient>>,
) -> Result<MarketOverview, String> {
    let top_n = top_n.unwrap_or(5);
    let overview = client
        .fetch_overview(&direction, top_n, log_overview_err)
        .await;

    let summary = MarketSummary {
        turnover: overview.turnover,
        turnover_delta: overview.turnover_delta,
        estimated_turnover: overview.estimated_turnover,
        up: overview.up,
        down: overview.down,
        flat: overview.flat,
    };
    crate::events::emit_or_warn(&app, "market-summary-updated", &summary);

    Ok(overview)
}

/// 市场概览轻量汇总：仅拉取两市成交额、较昨同期增量、预计全天成交额与涨跌平家数（跳过行业/概念榜单），
/// 供行情条顶部展示。若主窗口刚拉过完整概览，直接命中缓存。
#[tauri::command]
pub async fn get_market_summary(
    client: State<'_, Arc<MarketOverviewClient>>,
) -> Result<MarketSummary, String> {
    let summary = client
        .fetch_summary_cached(SUMMARY_CACHE_TTL, log_overview_err)
        .await;
    Ok(summary)
}

/// 获取大盘（上证领先 / 上证加权）的分时涨跌幅对照曲线。
/// `date` 为 `YYYY-MM-DD` 时取该历史交易日；缺省为当日实时曲线。
#[tauri::command]
pub async fn get_benchmark_intraday(
    id: String,
    date: Option<String>,
    board_client: State<'_, Arc<StockBoardClient>>,
    leading_client: State<'_, Arc<IndexLeadingClient>>,
) -> Result<Option<BenchmarkIntradayCurve>, String> {
    board_client
        .fetch_market_intraday(&id, &leading_client, date.as_deref())
        .await
        .map_err(|e| {
            crate::logging::warn_throttled(
                &format!("market.benchmark_intraday:{}", id),
                || format!("[market] 基准分时曲线获取失败 ({}): {}", id, e),
            );
            e.to_string()
        })
}

// 在同一把锁内读、修改和保存，避免两个窗口拿着旧快照覆盖对方的固定项。
#[tauri::command]
pub async fn get_board_trends(
    app: AppHandle,
    window: tauri::WebviewWindow,
    db: State<'_, Arc<Database>>,
    client: State<'_, tokio::sync::Mutex<BoardTrends>>,
    detail: State<'_, Arc<crate::TickerDetailState>>,
    stock: Option<String>,
    refresh: bool,
    pin: Option<(String, bool)>,
) -> Result<Snapshot, String> {
    let mut client = client.lock().await;
    // 快速划过多只股票时，跳过排队期间已经失效的查询。用户的固定和刷新操作仍执行。
    if window.label() == "ticker-detail" {
        if let Some(code) = stock.as_deref().filter(|_| !refresh && pin.is_none()) {
            let current = detail.target.lock().unwrap_or_else(|e| e.into_inner());
            if !detail.visible.load(std::sync::atomic::Ordering::SeqCst)
                || current.as_ref().is_none_or(|t| t.kind != "stock" || t.code != code)
            {
                return Err("悬停目标已切换".into());
            }
        }
    }
    sync_pool(&app, &db, &mut client, Some((stock.as_deref(), refresh, pin)))
        .await?
        .ok_or_else(|| "板块快照不可用".into())
}

type SnapshotRequest<'a> = (Option<&'a str>, bool, Option<(String, bool)>);

async fn sync_pool(
    app: &AppHandle,
    db: &Database,
    client: &mut BoardTrends,
    request: Option<SnapshotRequest<'_>>,
) -> Result<Option<Snapshot>, String> {
    let saved = db.get_setting(keys::BOARD_TREND_POOL).map_err(|e| e.to_string())?;
    let mut pool: Pool = saved.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    let previous = pool.clone();
    let data = if let Some((stock, refresh, pin)) = request {
        Some(client.snapshot(&mut pool, stock, refresh, pin).await.inspect_err(|_| client.invalidate_sample())?)
    } else {
        client.track(&mut pool).await;
        None
    };
    if pool != previous {
        let result = serde_json::to_string(&pool).map_err(|e| e.to_string())
            .and_then(|value| db.set_setting(keys::BOARD_TREND_POOL, &value).map_err(|e| e.to_string()));
        // 落库失败后下次重新采样，不能用未保存的锁定状态或连续计时。
        result.inspect_err(|_| client.invalidate_sample())?;
        crate::events::emit_or_warn(app, "board-pool-updated", &());
    }
    Ok(data)
}

pub fn spawn_board_tracker(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let client = app.state::<tokio::sync::Mutex<BoardTrends>>();
        let db = app.state::<Arc<Database>>();
        loop {
            if MarketSession::current().is_trading() {
                let mut guard = client.lock().await;
                if let Err(err) = sync_pool(&app, &db, &mut guard, None).await {
                    crate::logging::warn_throttled("market.board_pool", || format!("板块池同步失败: {err}"));
                }
            }
            // 每轮重新对齐墙钟，避免请求耗时累积导致错过 09:45。
            let ms = chrono::Utc::now().timestamp_millis().rem_euclid(30_000);
            tokio::time::sleep(Duration::from_millis((30_000 - ms) as u64)).await;
        }
    });
}
