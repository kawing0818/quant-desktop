use std::sync::OnceLock;

use super::v14_types::{
    V14BacktestBaseline, V14HistoryResponse, V14LiveTrackPoint, V14SeriesSummary, V14Tier,
};

const BASELINE_JSON: &str = include_str!("v14_backtest_baseline.json");

static BASELINE_CACHE: OnceLock<V14BacktestBaseline> = OnceLock::new();

pub fn load_baseline() -> &'static V14BacktestBaseline {
    BASELINE_CACHE.get_or_init(|| {
        serde_json::from_str(BASELINE_JSON).expect("embedded v14_backtest_baseline.json must parse")
    })
}

pub fn series_key(tier: V14Tier, exclude_688: bool) -> String {
    format!(
        "{}_{}",
        tier.as_key(),
        if exclude_688 { "no688" } else { "all" }
    )
}

/// Build the history/backtest view payload for the currently selected tier & 688 switch,
/// merging sealed 6-year backtest baseline with any post-launch live out-of-sample track points.
pub fn build_history_response(
    tier: V14Tier,
    exclude_688: bool,
    live_track: Vec<V14LiveTrackPoint>,
) -> V14HistoryResponse {
    let base = load_baseline();
    let key = series_key(tier, exclude_688);
    let selected = base
        .series
        .get(&key)
        .or_else(|| base.series.values().next())
        .expect("baseline must contain at least one series")
        .clone();

    // Include all 12 series summaries (both exclude_688 scopes) so config modals can
    // immediately preview CAGR/MaxDD when the user toggles the 688 switch before saving.
    let all_summaries: Vec<V14SeriesSummary> = base
        .series
        .iter()
        .map(|(k, s)| V14SeriesSummary {
            key: k.clone(),
            tier: s.tier.clone(),
            exclude_688: s.exclude_688,
            label: s.label.clone(),
            final_wan: s.final_wan,
            cagr_pct: s.cagr_pct,
            max_dd_pct: s.max_dd_pct,
            sharpe: s.sharpe,
            calmar: s.calmar,
            crash24_dd_pct: s.crash24_dd_pct,
        })
        .collect();

    let recent_trades = if exclude_688 {
        base.recent_trades_no688.clone()
    } else {
        base.recent_trades_all.clone()
    };

    V14HistoryResponse {
        period_start: base.period_start.clone(),
        period_end: base.period_end.clone(),
        universe_desc: base.universe_desc.clone(),
        cost_desc: base.cost_desc.clone(),
        dates: base.dates.clone(),
        benchmarks: base.benchmarks.clone(),
        selected,
        all_summaries,
        recent_trades,
        live_track,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_baseline_loads_all_12_series_and_trades() {
        let base = load_baseline();
        assert_eq!(base.series.len(), 12);
        assert!(base.dates.len() > 250);
        assert!(!base.recent_trades_no688.is_empty());
        assert!(!base.recent_trades_all.is_empty());

        let resp = build_history_response(V14Tier::D5Dom60, true, vec![]);
        assert_eq!(resp.selected.tier, "d5_dom60");
        assert!(resp.selected.exclude_688);
        assert!(resp.selected.cagr_pct > 18.0);
        assert!(resp.selected.max_dd_pct > -12.0);
        assert_eq!(resp.all_summaries.len(), 12);
    }
}
