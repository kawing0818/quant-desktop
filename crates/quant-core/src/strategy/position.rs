use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::domain::KLineData;

/// Daily MA periods used for nearby-MA detection across desktop and server.
pub const NEARBY_MA_PERIODS: [u32; 6] = [5, 10, 20, 30, 60, 120];

/// Extract `YYYY-MM-DD` date prefix from a bar date or ISO timestamp.
#[inline]
pub fn day_key(date_str: &str) -> &str {
    if date_str.len() >= 10 {
        &date_str[..10]
    } else {
        date_str
    }
}

/// User-entered holding cost & custom stop-loss / take-profit overrides.
/// Preserved across desktop, server, mobile PWA, and cloud sync snapshots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StockPosition {
    pub code: String,
    pub market: String,
    pub cost_price: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take_profit_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_stop_price: Option<f64>,
    #[serde(default)]
    pub partial_tp_done: bool,
    #[serde(default)]
    pub updated_at: String,
}

impl StockPosition {
    #[allow(clippy::too_many_arguments)]
    pub fn validated_new(
        code: String,
        market: String,
        cost_price: f64,
        quantity: Option<f64>,
        stop_loss_pct: Option<f64>,
        take_profit_pct: Option<f64>,
        stop_loss_price: Option<f64>,
        updated_at: String,
    ) -> Result<Self, String> {
        if !cost_price.is_finite() || cost_price <= 0.0 {
            return Err("成本价必须大于 0".to_string());
        }
        Ok(Self {
            code,
            market,
            cost_price,
            quantity: quantity.filter(|&v| v.is_finite() && v > 0.0),
            stop_loss_pct: stop_loss_pct.filter(|&v| v.is_finite() && v > 0.0 && v <= 50.0),
            take_profit_pct: take_profit_pct.filter(|&v| v.is_finite() && v > 0.0 && v <= 300.0),
            stop_loss_price: stop_loss_price.filter(|&v| v.is_finite() && v > 0.0),
            entry_date: None,
            auto_stop_price: None,
            partial_tp_done: false,
            updated_at,
        })
    }

    pub fn with_tracking(
        mut self,
        entry_date: Option<String>,
        auto_stop: Option<f64>,
        partial: bool,
    ) -> Result<Self, String> {
        if let Some(date) = entry_date.filter(|s| !s.is_empty()) {
            let valid = date.len() == 10
                && NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_ok()
                && date.as_str() <= day_key(&self.updated_at);
            if !valid {
                return Err("买入日期无效或晚于今天".to_string());
            }
            self.entry_date = Some(date);
        }
        self.auto_stop_price = auto_stop.filter(|p| p.is_finite() && *p > 0.0);
        self.partial_tp_done = partial;
        Ok(self)
    }
}

/// Drop an erroneous duplicate trailing bar when its close disagrees with live `prev_close`
/// while the second-to-last bar matches `prev_close` tightly.
pub fn trim_stale_last_close(closes: &[f64], prev_close: Option<f64>) -> &[f64] {
    let Some(pc) = prev_close else {
        return closes;
    };
    let len = closes.len();
    if len < 2 || !pc.is_finite() || pc <= 0.0 {
        return closes;
    }
    let last_close = closes[len - 1];
    let second_last = closes[len - 2];
    let err_last = (last_close - pc).abs();
    let err_second = (second_last - pc).abs();
    if err_second <= pc * 0.002 && err_last > pc * 0.005 {
        &closes[..len - 1]
    } else {
        closes
    }
}

/// Compute prior `(period - 1)` close sums for `[5, 10, 20, 30, 60, 120]` daily MAs,
/// excluding any bar dated `today_date` (or later) so live price fills the final slot.
pub fn compute_nearby_ma_prior_sums(
    bars: &[KLineData],
    today_date: &str,
    prev_close: Option<f64>,
) -> [Option<f64>; 6] {
    let prior: Vec<f64> = bars
        .iter()
        .filter(|b| day_key(&b.date) < today_date && b.close.is_finite() && b.close > 0.0)
        .map(|b| b.close)
        .collect();
    let closes = trim_stale_last_close(&prior, prev_close);
    let mut out = [None; 6];
    for (idx, &period) in NEARBY_MA_PERIODS.iter().enumerate() {
        let need = (period as usize).saturating_sub(1);
        if closes.len() >= need {
            let sum: f64 = closes[closes.len() - need..].iter().sum();
            out[idx] = Some(sum);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_position_bounds_and_entry_date() {
        assert!(StockPosition::validated_new(
            "sh600519".into(),
            "CN".into(),
            0.0,
            None,
            None,
            None,
            None,
            "2026-12-25T15:00:00".into(),
        )
        .is_err());

        let pos = StockPosition::validated_new(
            "sh600519".into(),
            "CN".into(),
            1500.0,
            Some(100.0),
            Some(8.0),
            Some(25.0),
            Some(1400.0),
            "2026-12-25T15:00:00".into(),
        )
        .unwrap()
        .with_tracking(Some("2026-12-20".into()), None, false)
        .unwrap();
        assert_eq!(pos.quantity, Some(100.0));
        assert_eq!(pos.entry_date.as_deref(), Some("2026-12-20"));
    }

    #[test]
    fn nearby_ma_prior_sums_excludes_today() {
        let bars: Vec<KLineData> = (1..=10)
            .map(|d| KLineData {
                date: format!("2026-12-{:02}", d),
                open: 10.0,
                high: 10.0,
                low: 10.0,
                close: d as f64,
                volume: 100,
                turnover: 1000.0,
            })
            .collect();
        let sums = compute_nearby_ma_prior_sums(&bars, "2026-12-10", Some(9.0));
        // MA5 needs prior 4 closes: 6+7+8+9 = 30
        assert_eq!(sums[0], Some(30.0));
        // MA10 needs prior 9 closes: 1+..+9 = 45
        assert_eq!(sums[1], Some(45.0));
        assert_eq!(sums[2], None);
    }
}
