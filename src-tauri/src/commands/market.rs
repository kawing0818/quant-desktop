use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, State};
use crate::cache::QuoteCache;
use crate::datasource::board_strength::{
    RadarMarketContext, RadarSymbolInput, StockBoardClient,
};
use crate::datasource::leading::IndexLeadingClient;
use crate::datasource::market::MarketOverviewClient;
use crate::datasource::market_clock::{beijing_today_dash, current_radar_timing, MarketSession};
use crate::db::Database;
use crate::domain::{
    sym_key, BenchmarkIntradayCurve, MarketOverview, MarketSummary, Quote, StockStrengthRadar,
};
use crate::strategy::StrategyEngine;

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

/// 批量获取自选列表的波段强弱雷达（逆势抗跌 / 回踩企稳 / 强板掉队 / 主线共振 / 回调观察 / 持续偏弱）。
#[tauri::command]
pub async fn get_strength_radars(
    symbols: Vec<crate::commands::quote::SymbolReq>,
    cache: State<'_, Arc<QuoteCache>>,
    db: State<'_, Arc<Database>>,
    board_client: State<'_, Arc<StockBoardClient>>,
    leading_client: State<'_, Arc<IndexLeadingClient>>,
    strategy_engine: State<'_, Arc<StrategyEngine>>,
    market_client: State<'_, Arc<MarketOverviewClient>>,
) -> Result<HashMap<String, StockStrengthRadar>, String> {
    let known_industries = db.get_stock_industry_map(86_400).unwrap_or_default();
    let market_mode = db
        .get_setting(crate::db::keys::CHART_COMPARE_MARKET_MODE)
        .ok()
        .flatten()
        .unwrap_or_else(|| "leading".to_string());

    let sym_pairs: Vec<(String, String)> = symbols
        .iter()
        .map(|s| (s.code.clone(), s.market.clone()))
        .collect();
    let (history, volume_ratios, vwaps, engine_breadth) =
        strategy_engine.radar_context_snapshot(&sym_pairs);

    let (market_up, market_down) = if engine_breadth.0 + engine_breadth.1 > 0 {
        engine_breadth
    } else {
        market_client
            .cached_summary(Duration::from_secs(120))
            .map(|s| (s.up, s.down))
            .unwrap_or((0, 0))
    };

    let (phase, allow_sector_lag, vol_progress) = current_radar_timing();
    let market_ctx = RadarMarketContext {
        phase,
        allow_sector_lag,
        vol_progress,
        today_bj: beijing_today_dash(),
        market_up,
        market_down,
    };

    let quotes: HashMap<String, Quote> = cache
        .get_all_quotes()
        .into_iter()
        .map(|q| (sym_key(&q.market, &q.code), q))
        .collect();

    let items: Vec<RadarSymbolInput> = symbols
        .into_iter()
        .map(|s| {
            let key = sym_key(&s.market, &s.code);
            let q = quotes.get(&key);
            RadarSymbolInput {
                code: s.code,
                market: s.market,
                live_pct: q.map(|x| x.change_pct),
                price: q.map(|x| x.price),
                high: q.map(|x| x.high),
                low: q.map(|x| x.low),
                volume: q.map(|x| x.volume as f64),
                volume_ratio: volume_ratios.get(&key).copied(),
                vwap: vwaps.get(&key).copied(),
                previous_kind: None,
            }
        })
        .collect();

    let (summaries, newly_discovered) = board_client
        .fetch_strength_radars(
            &items,
            &known_industries,
            &history,
            &market_ctx,
            &leading_client,
            &market_mode,
        )
        .await;

    if !newly_discovered.is_empty() {
        if let Err(e) = db.upsert_stock_industry_batch(&newly_discovered) {
            log::warn!("[market] 写入 stock_industry_cache 失败: {}", e);
        }
    }

    Ok(summaries)
}

/// 获取大盘（上证领先 / 上证加权）的当日分时涨跌幅对照曲线。
#[tauri::command]
pub async fn get_benchmark_intraday(
    id: String,
    board_client: State<'_, Arc<StockBoardClient>>,
    leading_client: State<'_, Arc<IndexLeadingClient>>,
) -> Result<Option<BenchmarkIntradayCurve>, String> {
    board_client
        .fetch_market_intraday(&id, &leading_client)
        .await
        .map_err(|e| {
            crate::logging::warn_throttled(
                &format!("market.benchmark_intraday:{}", id),
                || format!("[market] 基准分时曲线获取失败 ({}): {}", id, e),
            );
            e.to_string()
        })
}
