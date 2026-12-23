use std::sync::Arc;
use tauri::{AppHandle, State};

use crate::strategy::StrategyEngine;
use quant_core::strategy::{
    LiveSignal, StockPosition, StockStrategyProfile, StrategyOverviewResponse,
};

/// 获取全自选 A 股 1 年策略回测画像汇总（自动跳过 ETF/LOF/指数）。
#[tauri::command]
pub fn get_strategy_profiles(
    engine: State<'_, Arc<StrategyEngine>>,
) -> StrategyOverviewResponse {
    engine.get_overview()
}

/// 手动触发全部自选 A 股（或指定单只 A 股）的 1 年日 K 强制刷新与重新回测。
#[tauri::command]
pub async fn refresh_strategy_analysis(
    app_handle: AppHandle,
    engine: State<'_, Arc<StrategyEngine>>,
    code: Option<String>,
    market: Option<String>,
) -> Result<StrategyOverviewResponse, String> {
    if let (Some(c), Some(m)) = (code, market) {
        engine.refresh_single_stock(&app_handle, &c, &m).await?;
    } else {
        engine.sync_and_analyze_watchlist(&app_handle, true).await;
    }
    Ok(engine.get_overview())
}

/// 获取当前所有自选 A 股的实时买卖信号快照。
#[tauri::command]
pub fn get_live_signals(engine: State<'_, Arc<StrategyEngine>>) -> Vec<LiveSignal> {
    engine.get_live_signals()
}

/// 获取单只 A 股的 3 套策略横向对比与 1 年历史逐笔交易明细（供 K 线 B/S 标注与工作台展开）。
#[tauri::command]
pub fn get_stock_strategy_detail(
    engine: State<'_, Arc<StrategyEngine>>,
    code: String,
    market: String,
) -> Option<StockStrategyProfile> {
    engine.get_stock_detail(&code, &market)
}

/// 获取全部已录入的个股持仓成本列表。
#[tauri::command]
pub fn get_positions(engine: State<'_, Arc<StrategyEngine>>) -> Vec<StockPosition> {
    engine.get_positions()
}

/// 新增或更新单只 A 股的持仓成本与自定义止盈止损比例，并立即重算该股实时卖点。
#[tauri::command]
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

/// 清空单只 A 股的持仓成本记录，回退到纯技术/虚拟追踪卖点。
#[tauri::command]
pub fn delete_position(
    app_handle: AppHandle,
    engine: State<'_, Arc<StrategyEngine>>,
    code: String,
    market: String,
) -> Result<(), String> {
    engine.delete_position(&app_handle, &code, &market)
}
