use std::sync::Arc;
use tauri::{AppHandle, State};

use crate::strategy::StrategyEngine;
use quant_core::strategy::{
    StockPosition, V14Config, V14DashboardResponse, V14HistoryResponse, V14LedgerEntry,
    V14MarketSnapshot, V14Tier,
};

/// 获取 V14 全天候策略驾驶舱聚合状态（全市场快照 + 个人分仓状态 + 今日整手行动指令）。
#[tauri::command]
pub fn v14_get_dashboard(engine: State<'_, Arc<StrategyEngine>>) -> V14DashboardResponse {
    engine.get_dashboard()
}

/// 同步 V14 全市场数据与打分快照（优先 0.3 秒云端秒拉，离线或 `force_local=true` 时本地纯 Rust 增量计算）。
#[tauri::command]
pub async fn v14_sync_market(
    app_handle: AppHandle,
    engine: State<'_, Arc<StrategyEngine>>,
    force_local: Option<bool>,
) -> Result<V14MarketSnapshot, String> {
    engine
        .inner()
        .sync_market(&app_handle, force_local.unwrap_or(false))
        .await
}

/// 更新 V14 策略档位、投入本金与账户过滤开关。
#[tauri::command]
pub fn v14_update_config(
    app_handle: AppHandle,
    engine: State<'_, Arc<StrategyEngine>>,
    config: V14Config,
) -> Result<V14DashboardResponse, String> {
    engine.update_config(&app_handle, config)
}

/// 确认执行今日建议买卖指令，写入实盘账本、更新分仓轮换倒计时，并可选同步进 `V14策略持仓` 自选分组。
#[tauri::command]
pub fn v14_record_executions(
    app_handle: AppHandle,
    engine: State<'_, Arc<StrategyEngine>>,
    as_of_date: String,
    entries: Vec<V14LedgerEntry>,
    sync_to_watchlist: Option<bool>,
) -> Result<V14DashboardResponse, String> {
    engine.record_executions(
        &app_handle,
        as_of_date,
        entries,
        sync_to_watchlist.unwrap_or(true),
    )
}

/// 跳过今日某只买入候选股（如盘中涨停/停牌），自动递补全市场下一名并重算整手股数。
#[tauri::command]
pub fn v14_skip_candidate(
    app_handle: AppHandle,
    engine: State<'_, Arc<StrategyEngine>>,
    as_of_date: String,
    code: String,
) -> Result<V14DashboardResponse, String> {
    engine.skip_candidate(&app_handle, as_of_date, code)
}

/// 手动将当前 V14 实盘持仓一键同步至 `V14策略持仓` 自选分组与持仓成本表。
#[tauri::command]
pub fn v14_sync_to_watchlist(
    app_handle: AppHandle,
    engine: State<'_, Arc<StrategyEngine>>,
) -> Result<usize, String> {
    engine.sync_holdings_to_watchlist(&app_handle)
}

/// 重置 V14 实盘账本与分仓记录（保留当前策略档位与本金偏好）。
#[tauri::command]
pub fn v14_reset_ledger(
    app_handle: AppHandle,
    engine: State<'_, Arc<StrategyEngine>>,
) -> Result<V14DashboardResponse, String> {
    engine.reset_ledger(&app_handle)
}

/// 获取 V14 封板 6 年全市场回测基线（支持按档位与免 688 秒切）+ 上线后每日样本外跟踪曲线。
#[tauri::command]
pub fn v14_get_history(
    engine: State<'_, Arc<StrategyEngine>>,
    tier: Option<V14Tier>,
    exclude_star_688: Option<bool>,
) -> V14HistoryResponse {
    engine.get_history(tier, exclude_star_688)
}

// ── 保留的通用标的持仓成本与自定义止盈止损命令 ──

#[tauri::command]
pub fn get_positions(engine: State<'_, Arc<StrategyEngine>>) -> Vec<StockPosition> {
    engine.get_positions()
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn upsert_position(
    app_handle: AppHandle,
    engine: State<'_, Arc<StrategyEngine>>,
    code: String,
    market: String,
    cost_price: f64,
    quantity: Option<f64>,
    stop_loss_pct: Option<f64>,
    take_profit_pct: Option<f64>,
    stop_loss_price: Option<f64>,
    entry_date: Option<String>,
    auto_stop_price: Option<f64>,
    partial_tp_done: Option<bool>,
) -> Result<StockPosition, String> {
    engine.upsert_position(
        &app_handle,
        code,
        market,
        cost_price,
        quantity,
        stop_loss_pct,
        take_profit_pct,
        stop_loss_price,
        entry_date,
        auto_stop_price,
        partial_tp_done,
    )
}

#[tauri::command]
pub fn delete_position(
    app_handle: AppHandle,
    engine: State<'_, Arc<StrategyEngine>>,
    code: String,
    market: String,
) -> Result<(), String> {
    engine.delete_position(&app_handle, &code, &market)
}
