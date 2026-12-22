use chrono::{DateTime, Datelike, FixedOffset, NaiveTime, TimeZone, Timelike, Utc, Weekday};
use crate::domain::RadarPhase;

const CST_OFFSET_SECS: i32 = 8 * 3600;

/// Current time in China Standard Time (UTC+8), independent of the host timezone.
pub fn beijing_now() -> DateTime<FixedOffset> {
    let cst = FixedOffset::east_opt(CST_OFFSET_SECS).expect("UTC+8 is a valid offset");
    Utc::now().with_timezone(&cst)
}

/// Current Beijing calendar date formatted as `YYYY-MM-DD`.
pub fn beijing_today_dash() -> String {
    beijing_now().format("%Y-%m-%d").to_string()
}

/// Current Beijing calendar date formatted as `YYYYMMDD`.
pub fn beijing_today_compact() -> String {
    beijing_now().format("%Y%m%d").to_string()
}

/// Current Beijing timestamp formatted as `YYYY-MM-DDTHH:MM:SS`.
pub fn beijing_now_iso() -> String {
    beijing_now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Extract 8 ASCII digits (`YYYYMMDD`) from `"YYYY-MM-DD"` or `"YYYYMMDD"`.
pub(super) fn normalize_yyyymmdd(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    (digits.len() == 8).then_some(digits)
}

/// Format `"YYYYMMDD"` as `"YYYY-MM-DD"`; pass other strings through unchanged.
pub(super) fn format_yyyymmdd_dash(raw: &str) -> String {
    if raw.len() == 8 && raw.bytes().all(|b| b.is_ascii_digit()) {
        format!("{}-{}-{}", &raw[0..4], &raw[4..6], &raw[6..8])
    } else {
        raw.to_string()
    }
}

/// Parse `"YYYY-MM-DD"` or `"YYYYMMDD"` into `(compact_u32, "YYYY-MM-DD")` with basic range checks.
pub(super) fn parse_yyyymmdd(raw: &str) -> Option<(u32, String)> {
    let digits = normalize_yyyymmdd(raw)?;
    let m: u32 = digits[4..6].parse().ok()?;
    let d: u32 = digits[6..8].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((digits.parse().ok()?, format_yyyymmdd_dash(&digits)))
}

/// Convert a UTC `DateTime` to Beijing time (UTC+8).
#[allow(dead_code)]
pub fn to_beijing(dt: DateTime<Utc>) -> DateTime<FixedOffset> {
    let cst = FixedOffset::east_opt(CST_OFFSET_SECS).expect("UTC+8 is a valid offset");
    cst.from_utc_datetime(&dt.naive_utc())
}

/// A-share market trading session
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MarketSession {
    /// Before 9:30 AM — pre-market
    PreOpen,
    /// 9:30–11:30 AM — morning trading
    MorningTrade,
    /// 11:30 AM–1:00 PM — lunch break
    LunchBreak,
    /// 1:00–3:00 PM — afternoon trading
    AfternoonTrade,
    /// After 3:00 PM or weekend/holiday — closed
    Closed,
}

impl MarketSession {
    /// Determine the current A-share market session (China Standard Time / UTC+8).
    /// Uses a fixed UTC+8 offset instead of the system local timezone so that
    /// session detection is correct regardless of where the user is located.
    pub fn current() -> Self {
        let now = beijing_now();

        // Check weekend
        match now.weekday() {
            Weekday::Sat | Weekday::Sun => return Self::Closed,
            _ => {}
        }

        let time = now.time();

        let morning_start = NaiveTime::from_hms_opt(9, 30, 0).expect("valid time constant");
        let morning_end = NaiveTime::from_hms_opt(11, 30, 0).expect("valid time constant");
        let afternoon_start = NaiveTime::from_hms_opt(13, 0, 0).expect("valid time constant");
        let afternoon_end = NaiveTime::from_hms_opt(15, 0, 0).expect("valid time constant");

        if time < morning_start {
            Self::PreOpen
        } else if time < morning_end {
            Self::MorningTrade
        } else if time < afternoon_start {
            Self::LunchBreak
        } else if time < afternoon_end {
            Self::AfternoonTrade
        } else {
            Self::Closed
        }
    }

    /// Whether the session is an active continuous trading window (9:30–11:30 or 13:00–15:00).
    pub fn is_trading(&self) -> bool {
        matches!(self, Self::MorningTrade | Self::AfternoonTrade)
    }

    /// Recommended polling interval in seconds for this session
    pub fn recommended_interval(&self) -> u64 {
        match self {
            Self::MorningTrade | Self::AfternoonTrade => 2,
            Self::PreOpen => 5,
            Self::LunchBreak => 10,
            Self::Closed => 30,
        }
    }

    /// 市场概览(成交额 + 涨跌家数 + 板块榜)的建议轮询间隔(秒)。
    ///
    /// 与 `recommended_interval`(个股报价)刻意分开:概览是聚合摘要,不需要 2s 那种
    /// 粒度,且它打的是东财 clist / 涨跌分布接口,有频控。盘中维持 60s 不变;休市
    /// 这几块数据完全不动,退避到 5 分钟,避免夜间和周末整夜空转。
    pub fn overview_interval(&self) -> u64 {
        match self {
            Self::MorningTrade | Self::AfternoonTrade => 60,
            Self::PreOpen => 60,
            Self::LunchBreak => 120,
            Self::Closed => 300,
        }
    }

    /// Human-readable session name
    pub fn name(&self) -> &str {
        match self {
            Self::PreOpen => "盘前",
            Self::MorningTrade => "早盘",
            Self::LunchBreak => "午休",
            Self::AfternoonTrade => "午盘",
            Self::Closed => "休市",
        }
    }
}

/// Empirical A-share cumulative intraday volume progress curve knots
/// `(minutes_elapsed_since_0930_excluding_lunch, cumulative_share_of_full_day_volume)`.
const EMPIRICAL_VOL_PROGRESS_KNOTS: &[(u32, f64)] = &[
    (0, 0.05),
    (15, 0.253),
    (30, 0.374),
    (45, 0.458),
    (60, 0.524),
    (90, 0.615),
    (120, 0.688),
    (135, 0.736),
    (150, 0.774),
    (180, 0.839),
    (210, 0.899),
    (225, 0.937),
    (240, 1.0),
];

/// Piecewise-linear empirical A-share cumulative volume progress curve (0..=240 trading minutes).
pub fn empirical_volume_progress(minutes_elapsed: u32) -> f64 {
    if minutes_elapsed == 0 {
        return EMPIRICAL_VOL_PROGRESS_KNOTS[0].1;
    }
    if minutes_elapsed >= 240 {
        return 1.0;
    }
    for win in EMPIRICAL_VOL_PROGRESS_KNOTS.windows(2) {
        let (x0, y0) = win[0];
        let (x1, y1) = win[1];
        if minutes_elapsed >= x0 && minutes_elapsed <= x1 {
            let t = (minutes_elapsed - x0) as f64 / (x1 - x0) as f64;
            return y0 + (y1 - y0) * t;
        }
    }
    1.0
}

/// Classify a Beijing wall-clock time into `(RadarPhase, allow_sector_lag, vol_progress)`.
pub fn radar_phase_at(weekday: Weekday, hour: u32, minute: u32) -> (RadarPhase, bool, f64) {
    if matches!(weekday, Weekday::Sat | Weekday::Sun) {
        return (RadarPhase::Closed, true, 1.0);
    }
    let hm = hour * 60 + minute;
    if hm < 9 * 60 + 30 || hm >= 15 * 60 {
        (RadarPhase::Closed, true, 1.0)
    } else if hm < 10 * 60 {
        let elapsed = hm - (9 * 60 + 30);
        (RadarPhase::Early, false, empirical_volume_progress(elapsed))
    } else if hm < 11 * 60 + 30 {
        let elapsed = hm - (9 * 60 + 30);
        let allow_lag = hm >= 10 * 60 + 30;
        (RadarPhase::Intraday, allow_lag, empirical_volume_progress(elapsed))
    } else if hm < 13 * 60 {
        (RadarPhase::Intraday, true, empirical_volume_progress(120))
    } else if hm < 14 * 60 + 30 {
        let elapsed = 120 + (hm - 13 * 60);
        (RadarPhase::Intraday, true, empirical_volume_progress(elapsed))
    } else {
        let elapsed = 120 + (hm - 13 * 60);
        (RadarPhase::Late, true, empirical_volume_progress(elapsed))
    }
}

/// Current Swing Strength Radar session timing in Beijing time (UTC+8).
pub fn current_radar_timing() -> (RadarPhase, bool, f64) {
    let now = beijing_now();
    radar_phase_at(now.weekday(), now.hour(), now.minute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_interval_backs_off_outside_trading() {
        assert_eq!(MarketSession::MorningTrade.overview_interval(), 60);
        assert_eq!(MarketSession::AfternoonTrade.overview_interval(), 60);
        assert_eq!(MarketSession::PreOpen.overview_interval(), 60);
        assert_eq!(MarketSession::LunchBreak.overview_interval(), 120);
        assert_eq!(MarketSession::Closed.overview_interval(), 300);
    }

    /// 概览间隔必须比同期的个股报价间隔慢 —— 它是聚合摘要,且打的接口有频控。
    #[test]
    fn overview_interval_is_slower_than_quote_interval() {
        for s in [
            MarketSession::PreOpen,
            MarketSession::MorningTrade,
            MarketSession::LunchBreak,
            MarketSession::AfternoonTrade,
            MarketSession::Closed,
        ] {
            assert!(
                s.overview_interval() > s.recommended_interval(),
                "{:?}: overview {} 应慢于 quote {}",
                s,
                s.overview_interval(),
                s.recommended_interval()
            );
        }
    }

    #[test]
    fn is_trading_matches_active_sessions_only() {
        assert!(!MarketSession::PreOpen.is_trading());
        assert!(MarketSession::MorningTrade.is_trading());
        assert!(!MarketSession::LunchBreak.is_trading());
        assert!(MarketSession::AfternoonTrade.is_trading());
        assert!(!MarketSession::Closed.is_trading());
    }

    #[test]
    fn beijing_clock_helpers_have_expected_formats() {
        let dash = beijing_today_dash();
        let compact = beijing_today_compact();
        let iso = beijing_now_iso();
        assert_eq!(dash.len(), 10);
        assert_eq!(compact.len(), 8);
        assert_eq!(dash.replace('-', ""), compact);
        assert_eq!(iso.len(), 19);
        assert!(iso.starts_with(&dash));
        assert_eq!(iso.as_bytes()[10], b'T');
    }

    #[test]
    fn radar_phase_and_volume_progress_follow_beijing_session_schedule() {
        assert_eq!(radar_phase_at(Weekday::Mon, 9, 20), (RadarPhase::Closed, true, 1.0));

        let (p_early, lag_early, vp_early) = radar_phase_at(Weekday::Mon, 9, 40);
        assert_eq!(p_early, RadarPhase::Early);
        assert!(!lag_early);
        assert!((vp_early - (0.05 + (10.0 / 15.0) * (0.253 - 0.05))).abs() < 1e-9);

        let (p_intra1, lag_intra1, vp_intra1) = radar_phase_at(Weekday::Tue, 10, 15);
        assert_eq!(p_intra1, RadarPhase::Intraday);
        assert!(!lag_intra1);
        assert!((vp_intra1 - 0.458).abs() < 1e-9);

        let (p_intra2, lag_intra2, vp_intra2) = radar_phase_at(Weekday::Wed, 10, 35);
        assert_eq!(p_intra2, RadarPhase::Intraday);
        assert!(lag_intra2);
        assert!((vp_intra2 - (0.524 + (5.0 / 30.0) * (0.615 - 0.524))).abs() < 1e-9);

        let (p_lunch, lag_lunch, vp_lunch) = radar_phase_at(Weekday::Thu, 12, 0);
        assert_eq!(p_lunch, RadarPhase::Intraday);
        assert!(lag_lunch);
        assert!((vp_lunch - 0.688).abs() < 1e-9);

        let (p_late, lag_late, vp_late) = radar_phase_at(Weekday::Fri, 14, 40);
        assert_eq!(p_late, RadarPhase::Late);
        assert!(lag_late);
        assert!((vp_late - (0.899 + (10.0 / 15.0) * (0.937 - 0.899))).abs() < 1e-9);

        assert_eq!(radar_phase_at(Weekday::Fri, 15, 5), (RadarPhase::Closed, true, 1.0));
        assert_eq!(radar_phase_at(Weekday::Sat, 10, 30), (RadarPhase::Closed, true, 1.0));
        assert_eq!(radar_phase_at(Weekday::Sun, 14, 0), (RadarPhase::Closed, true, 1.0));

        assert!((empirical_volume_progress(0) - 0.05).abs() < 1e-9);
        assert!((empirical_volume_progress(120) - 0.688).abs() < 1e-9);
        assert!((empirical_volume_progress(240) - 1.0).abs() < 1e-9);
        assert!((empirical_volume_progress(300) - 1.0).abs() < 1e-9);
    }
}
