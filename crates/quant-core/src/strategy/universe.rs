use crate::datasource::cn_category;

/// 是否纳入量化波段分析与实时买卖点系统的标的。
///
/// 明确只处理 A 股个股（`market == "CN"` 且 `cn_category(code) == "GP-A"`），
/// 自动排除 ETF（sh5xxxxx / sz159xxx）、LOF（sz16xxxx）、指数（ZS）、B 股及港美股。
pub fn is_eligible_a_share(code: &str, market: &str) -> bool {
    market.eq_ignore_ascii_case("CN") && cn_category(code) == "GP-A"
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

/// 为 A 股个股匹配对应的基准大盘指数代码（腾讯/系统标准全码，无 `s_` 前缀）。
///
/// - 创业板（sz30xxxx）→ 创业板指 `sz399006`
/// - 科创板（sh68xxxx）→ 科创50 `sh000688`
/// - 北交所（bjxxxxxx）→ 北证50 `bj899050`
/// - 沪深主板（sh60xxxx / sz00xxxx 等）→ 上证指数 `sh000001`
pub fn benchmark_index_for(code: &str) -> &'static str {
    if code.starts_with("sz30") {
        "sz399006"
    } else if code.starts_with("sh68") {
        "sh000688"
    } else if code.starts_with("bj") {
        "bj899050"
    } else {
        "sh000001"
    }
}

/// 全部可能需要同步的基准指数列表（供后台日 K 预热同步使用）。
pub const BENCHMARK_INDICES: &[(&str, &str)] = &[
    ("sh000001", "上证指数"),
    ("sz399006", "创业板指"),
    ("sh000688", "科创50"),
    ("bj899050", "北证50"),
];

/// 按 A 股板块返回常规涨跌停幅度（如 0.10 / 0.20 / 0.30），用于回测中识别一字板不可成交。
pub fn limit_rate_for(code: &str) -> f64 {
    if code.starts_with("bj") {
        0.30
    } else if code.starts_with("sz30") || code.starts_with("sh68") {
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

        // ETF / LOF / Index / B-share / non-CN must all be excluded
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
        assert_eq!(benchmark_index_for("sz300750"), "sz399006");
        assert_eq!(benchmark_index_for("sh688981"), "sh000688");
        assert_eq!(benchmark_index_for("bj920185"), "bj899050");

        assert!((limit_rate_for("sh600519") - 0.10).abs() < 1e-9);
        assert!((limit_rate_for("sz300750") - 0.20).abs() < 1e-9);
        assert!((limit_rate_for("sh688981") - 0.20).abs() < 1e-9);
        assert!((limit_rate_for("bj920185") - 0.30).abs() < 1e-9);
    }
}
