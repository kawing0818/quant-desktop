pub mod position;
pub mod universe;
pub mod v14_db;
pub mod v14_engine;
pub mod v14_fetcher;
pub mod v14_history;
pub mod v14_planner;
pub mod v14_types;

pub use position::{
    compute_nearby_ma_prior_sums, day_key, trim_stale_last_close, StockPosition, NEARBY_MA_PERIODS,
};
pub use universe::{
    benchmark_index_for, is_cn_etf, is_eligible_a_share, is_strategy_eligible, limit_rate_for,
    round_trip_cost_rate_for, supports_position, BENCHMARK_INDICES, ETF_ROUND_TRIP_COST_RATE,
    STOCK_ROUND_TRIP_COST_RATE,
};
pub use v14_db::V14MarketDb;
pub use v14_engine::{
    compute_v14_snapshot, Intraday30mFeatures, BOND_ETF_CODE, BOND_ETF_NAME, POOL_DOM6, POOL_G10,
};
pub use v14_fetcher::{fetch_intraday_30m_features, sync_and_compute_v14};
pub use v14_history::{build_history_response, load_baseline, series_key};
pub use v14_planner::{
    add_trading_days, build_action_plan, record_executions, round_lot_shares,
    skip_candidate_for_date, trading_days_between,
};
pub use v14_types::{
    default_tranches, V14ActionPlan, V14BacktestBaseline, V14BacktestSeries, V14Config,
    V14DashboardResponse, V14EngineKind, V14EtfItem, V14EtfTargetView, V14FactorBreakdown,
    V14GoldenCheck, V14HeldCheck, V14HistoricalTrade, V14HistoryResponse, V14Holding,
    V14LedgerEntry, V14LiveTrackPoint, V14MarketSnapshot, V14NavPoint, V14OrderAction,
    V14PlanStatus, V14RiskAlert, V14SeriesSummary, V14ShieldStatus, V14StockCandidate,
    V14SyncProgress, V14Thermometer, V14Tier, V14TradeOrder, V14Tranche, V14TrancheStatus,
    V14UserState,
};
