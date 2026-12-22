use crate::datasource::cn_category;

/// ETF 双边综合交易成本（免印花税，低佣金 + 低滑点 = 0.15%）。
pub const ETF_ROUND_TRIP_COST_RATE: f64 = 0.0015;

/// A 股个股双边综合交易成本（买入万2.5佣金 + 卖出万2.5佣金 + 卖出万5印花税 + 双边0.2%滑点 = 0.30%）。
pub const STOCK_ROUND_TRIP_COST_RATE: f64 = 0.003;

/// 是否为 A 股场内 ETF（`market == "CN"` 且 `cn_category(code) == "ETF"`）。
pub fn is_cn_etf(code: &str, market: &str) -> bool {
    market.eq_ignore_ascii_case("CN") && cn_category(code) == "ETF"
}

/// 是否为 A 股个股（`market == "CN"` 且 `cn_category(code) == "GP-A"`）。
///
/// 仅包含沪深京 A 股个股，用于主行业映射等个股专属能力。
pub fn is_eligible_a_share(code: &str, market: &str) -> bool {
    market.eq_ignore_ascii_case("CN") && cn_category(code) == "GP-A"
}

/// 是否纳入量化波段分析与实时买卖点系统的标的（A 股个股与场内 ETF）。
///
/// 自动排除 LOF（sz16xxxx）、指数（ZS）、B 股及港美股。
pub fn is_strategy_eligible(code: &str, market: &str) -> bool {
    market.eq_ignore_ascii_case("CN") && matches!(cn_category(code), "GP-A" | "ETF")
}

/// 返回标的对应的双边综合交易成本率（ETF 0.15%，个股 0.30%）。
pub fn round_trip_cost_rate_for(code: &str, market: &str) -> f64 {
    if is_cn_etf(code, market) {
        ETF_ROUND_TRIP_COST_RATE
    } else {
        STOCK_ROUND_TRIP_COST_RATE
    }
}

/// 是否支持记录持仓成本与展示图表成本线（A 股个股、ETF、LOF、B 股及港美股均支持；仅排除指数）。
pub fn supports_position(code: &str, market: &str) -> bool {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return false;
    }
    let normalized = trimmed.strip_prefix("s_").unwrap_or(trimmed);
    if market.eq_ignore_ascii_case("CN") && cn_category(normalized) == "ZS" {
        return false;
    }
    true
}

/// 为 A 股个股或场内 ETF 匹配对应的基准大盘指数代码（腾讯/系统标准全码，无 `s_` 前缀）。
///
/// - 科创板 / 科创 ETF（sh68xxxx / sh588xxx）→ 科创50 `sh000688`
/// - 创业板 / 创业板 ETF（sz30xxxx / sz159915 / sz159949 / sz159977 / sz159952）→ 创业板指 `sz399006`
/// - 北交所（bjxxxxxx）→ 北证50 `bj899050`
/// - 其他（沪深主板 / 宽基 ETF 等）→ 上证指数 `sh000001`
pub fn benchmark_index_for(code: &str) -> &'static str {
    if code.starts_with("sh68") || code.starts_with("sh588") {
        "sh000688"
    } else if code.starts_with("sz30")
        || matches!(code, "sz159915" | "sz159949" | "sz159977" | "sz159952")
    {
        "sz399006"
    } else if code.starts_with("bj") {
        "bj899050"
    } else {
        "sh000001"
    }
}

/// 全部可能需要同步的基准指数列表（供后台日 K 预热同步使用）。
pub const BENCHMARK_INDICES: &[(&str, &str)] = &[
    ("sh000001", "上证指数"),
    ("sh000852", "中证1000"),
    ("sz399006", "创业板指"),
    ("sh000688", "科创50"),
    ("bj899050", "北证50"),
];

/// 按 A 股/ETF 板块返回常规涨跌停幅度（如 0.10 / 0.20 / 0.30），用于回测中识别一字板不可成交。
pub fn limit_rate_for(code: &str) -> f64 {
    if code.starts_with("bj") {
        0.30
    } else if code.starts_with("sz30")
        || code.starts_with("sh68")
        || code.starts_with("sh588")
        || matches!(code, "sz159915" | "sz159949" | "sz159977" | "sz159952")
    {
        0.20
    } else {
        0.10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_out_etf_lof_indices_and_non_cn() {
        assert!(is_eligible_a_share("sh600519", "CN"));
        assert!(is_eligible_a_share("sz000001", "CN"));
        assert!(is_eligible_a_share("sz300750", "CN"));
        assert!(is_eligible_a_share("sh688981", "CN"));
        assert!(is_eligible_a_share("bj920185", "CN"));

        // ETF / LOF / Index / B-share / non-CN must all be excluded from GP-A-only check
        assert!(!is_eligible_a_share("sh510300", "CN"));
        assert!(!is_eligible_a_share("sh588000", "CN"));
        assert!(!is_eligible_a_share("sz159915", "CN"));
        assert!(!is_eligible_a_share("sz161725", "CN"));
        assert!(!is_eligible_a_share("sh000001", "CN"));
        assert!(!is_eligible_a_share("sz399006", "CN"));
        assert!(!is_eligible_a_share("bj899050", "CN"));
        assert!(!is_eligible_a_share("sh900901", "CN"));
        assert!(!is_eligible_a_share("00700", "HK"));
        assert!(!is_eligible_a_share("AAPL", "US"));
    }

    #[test]
    fn strategy_eligibility_includes_cn_etfs_and_excludes_non_eligible() {
        assert!(is_cn_etf("sh510300", "CN"));
        assert!(is_cn_etf("sh588000", "CN"));
        assert!(is_cn_etf("sz159915", "CN"));
        assert!(!is_cn_etf("sh600519", "CN"));
        assert!(!is_cn_etf("sz161725", "CN"));
        assert!(!is_cn_etf("sh510300", "HK"));

        assert!(is_strategy_eligible("sh600519", "CN"));
        assert!(is_strategy_eligible("sz300750", "CN"));
        assert!(is_strategy_eligible("sh510300", "CN"));
        assert!(is_strategy_eligible("sh588000", "CN"));
        assert!(is_strategy_eligible("sz159915", "CN"));

        assert!(!is_strategy_eligible("sz161725", "CN"));
        assert!(!is_strategy_eligible("sh000001", "CN"));
        assert!(!is_strategy_eligible("sz399006", "CN"));
        assert!(!is_strategy_eligible("bj899050", "CN"));
        assert!(!is_strategy_eligible("sh900901", "CN"));
        assert!(!is_strategy_eligible("00700", "HK"));
        assert!(!is_strategy_eligible("AAPL", "US"));
    }

    #[test]
    fn round_trip_cost_rate_distinguishes_etf_and_stock() {
        assert!((round_trip_cost_rate_for("sh510300", "CN") - ETF_ROUND_TRIP_COST_RATE).abs() < 1e-12);
        assert!((round_trip_cost_rate_for("sh588000", "CN") - 0.0015).abs() < 1e-12);
        assert!((round_trip_cost_rate_for("sz159915", "CN") - 0.0015).abs() < 1e-12);
        assert!((round_trip_cost_rate_for("sh600519", "CN") - 0.003).abs() < 1e-12);
        assert!((round_trip_cost_rate_for("sz300750", "CN") - 0.003).abs() < 1e-12);
    }

    #[test]
    fn supports_position_allows_etf_lof_and_stocks_but_excludes_indices() {
        assert!(supports_position("sh600519", "CN"));
        assert!(supports_position("sh510300", "CN"));
        assert!(supports_position("sh588000", "CN"));
        assert!(supports_position("sz159915", "CN"));
        assert!(supports_position("sz161725", "CN"));
        assert!(supports_position("sh900901", "CN"));
        assert!(supports_position("00700", "HK"));
        assert!(supports_position("AAPL", "US"));

        assert!(!supports_position("sh000001", "CN"));
        assert!(!supports_position("s_sh000001", "CN"));
        assert!(!supports_position("sz399006", "CN"));
        assert!(!supports_position("bj899050", "CN"));
        assert!(!supports_position("", "CN"));
    }

    #[test]
    fn maps_benchmark_index_and_limit_rate() {
        assert_eq!(benchmark_index_for("sh600519"), "sh000001");
        assert_eq!(benchmark_index_for("sz000858"), "sh000001");
        assert_eq!(benchmark_index_for("sh510300"), "sh000001");
        assert_eq!(benchmark_index_for("sz300750"), "sz399006");
        assert_eq!(benchmark_index_for("sz159915"), "sz399006");
        assert_eq!(benchmark_index_for("sz159949"), "sz399006");
        assert_eq!(benchmark_index_for("sz159977"), "sz399006");
        assert_eq!(benchmark_index_for("sz159952"), "sz399006");
        assert_eq!(benchmark_index_for("sh688981"), "sh000688");
        assert_eq!(benchmark_index_for("sh588000"), "sh000688");
        assert_eq!(benchmark_index_for("bj920185"), "bj899050");

        assert!((limit_rate_for("sh600519") - 0.10).abs() < 1e-9);
        assert!((limit_rate_for("sh510300") - 0.10).abs() < 1e-9);
        assert!((limit_rate_for("sz300750") - 0.20).abs() < 1e-9);
        assert!((limit_rate_for("sz159915") - 0.20).abs() < 1e-9);
        assert!((limit_rate_for("sz159949") - 0.20).abs() < 1e-9);
        assert!((limit_rate_for("sh688981") - 0.20).abs() < 1e-9);
        assert!((limit_rate_for("sh588000") - 0.20).abs() < 1e-9);
        assert!((limit_rate_for("bj920185") - 0.30).abs() < 1e-9);
    }
}
