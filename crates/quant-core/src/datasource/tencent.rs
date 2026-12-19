use async_trait::async_trait;
use crate::domain::*;
use crate::domain::AppError;
use super::{
    headers::{self, TENCENT_REFERER},
    resolve_cn_symbol, split_js_assignment, DataSource, INDEX_CODES,
};

const TENCENT_URL: &str = "http://qt.gtimg.cn/q=";

/// 解析腾讯 K 线数组为 KLineData（日 K / 分钟 K 共用）。
/// 腾讯 K 线数组格式：`[date, open, close, high, low, volume, turnover_opt?, ...]`
/// - `volume` 单位随板块变化：科创板（688/689）是**股**，其余是**手**；由调用方用
///   `volume_in_shares()` 判断后传 `volume_already_in_shares`，此处不再各自猜。
/// - 日 K：`["2026-06-19", "开", "收", "高", "低", "量", "额", ...]`（≥6 元素，turnover 在 index 6）
/// - 分钟 K：`["202606180935", "开", "收", "高", "低", "量", "{}"|金额|缺失, 金额?|缺失]`
///   分钟K的 turnover 位置不固定(腾讯接口版本差异)，扫描 index 6/7 取首个可解析数值。
///   index 6 既可能是 JSON 空对象 {} (由 as_str 返回 None 自动跳过), 也可能是金额字符串或缺失;
///   index 7 同样可能是金额字符串或缺失。
///   注: (6..=7) 扫描基于**实际观察到的**腾讯 m1/m5/m15/m30/m60 响应格式(已知 index 6/7 仅承载 turnover 或空对象),
///   非接口文档; 若上游格式演进(index 6/7 改为均价等其它数值字段)需重新核实, 避免误取非金额数值写入 turnover。
///   **重要**：腾讯 mkline API 分钟K线时间戳采用同花顺惯例：
///   - 1 分钟 K：返回周期**开始**时间（如 `202608070930` → 09:30）
///   - 5/15/30/60 分钟 K：返回周期**结束**时间（如 30 分钟 `202608071000` → 10:00）
///   两种格式均为行业惯例，直接透传即可，无需时间偏移修正。
/// `span_minutes` 控制：Some(span) 为分钟 K（date 格式转换 + 时间偏移修正 + turnover 扫描 6-7），
/// None 为日/周/月 K（date 直接使用为 `t.to_string()` + turnover 仅 index 6）。
fn parse_kline_bar(
    arr: &[serde_json::Value],
    span_minutes: Option<u32>,
    volume_already_in_shares: bool,
) -> Option<crate::domain::KLineData> {
    // 必须字段：date, open, close, high, low, volume（索引 0-5）
    if arr.len() < 6 {
        return None;
    }
    let t = arr[0].as_str()?;
    let date = if span_minutes.is_some() {
        if t.len() >= 12 {
            // 腾讯 mkline 分钟 K 时间戳直接透传
            let naive = chrono::NaiveDateTime::parse_from_str(t, "%Y%m%d%H%M").ok()?;
            naive.format("%Y-%m-%d %H:%M").to_string()
        } else {
            // 时间戳格式异常时降级为原始字符串（防御性处理）
            t.to_string()
        }
    } else {
        t.to_string()
    };
    let open: f64 = arr[1].as_str()?.parse().ok()?;
    let close: f64 = arr[2].as_str()?.parse().ok()?;
    let high: f64 = arr[3].as_str()?.parse().ok()?;
    let low: f64 = arr[4].as_str()?.parse().ok()?;
    let raw_volume: f64 = arr[5].as_str()?.parse().unwrap_or(0.0);
    let volume: u64 = if volume_already_in_shares {
        raw_volume as u64
    } else {
        (raw_volume * super::VOLUME_HANDS_TO_SHARES as f64) as u64
    };
    // 分钟K 的 turnover 位置随腾讯接口版本变化: index 6 可能是 JSON 空对象 {}、金额字符串或缺失,
    // index 7 也可能是金额字符串或缺失。因此扫描 index 6 与 7, 取首个 as_str 非空且可解析为 f64 的字符串。
    // (扫描范围基于实际观察到的 m1/m5/m15/m30/m60 响应, 非接口文档, 详见函数上方注释。)
    //
    // 日/周/月 K：
    // - `newfqkline`（proxy.finance.qq.com）格式为：
    //   `[date, open, close, high, low, volume, ex_div_obj, turnover_rate, turnover_wan, ...]`
    //   index 6 是分红除权对象（通常为 `{}`），index 7 是换手率（%），index 8 是成交额（万元）。
    // - 旧 `fqkline`（ifzq.gtimg.cn）为 6 元素无成交额，或 7 元素时 index 6 直接为成交额字符串。
    let turnover: f64 = if span_minutes.is_some() {
        (6..=7)
            .filter_map(|i| arr.get(i))
            .filter_map(|v| v.as_str())
            .filter_map(|s| s.parse::<f64>().ok())
            .next()
            .unwrap_or(0.0)
    } else if let Some(v) = arr
        .get(6)
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok())
    {
        v
    } else if let Some(wan) = arr
        .get(8)
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok())
    {
        (super::normalize_turnover(wan) * 100.0).round() / 100.0
    } else {
        0.0
    };
    Some(crate::domain::KLineData {
        date,
        open,
        high,
        low,
        close,
        volume,
        turnover,
    })
}

pub struct TencentAdapter;

/// 腾讯接口的成交量单位随板块变化：科创板（688/689）直接给**股**，其余板块
/// （沪深主板/创业板、ETF/LOF/可转债、北交所）给**手**。用代码前缀判断，因为
/// 实时行情行末尾虽有 `100` 标记、K 线接口却没有，按前缀才能让两者口径一致。
///
/// 实测（2026-12）：`v_sh688009` 的字段 6 = 22,501,655，与成交额/价格算出的股数
/// 吻合，而新浪对同一标的给 22,622,405（股）；`v_sh588000` 的字段 6 仍是手。
pub(super) fn volume_in_shares(tencent_code: &str) -> bool {
    let digits = tencent_code
        .strip_prefix("sh")
        .or_else(|| tencent_code.strip_prefix("sz"))
        .or_else(|| tencent_code.strip_prefix("bj"))
        .unwrap_or(tencent_code);
    digits.starts_with("688") || digits.starts_with("689")
}

/// Fetch 5-level bid/ask order book via Tencent's quote endpoint (shared by `SinaAdapter`).
pub(super) async fn fetch_tencent_depth(
    code: &str,
    market: &str,
    source_name: &str,
) -> Result<crate::domain::Depth, AppError> {
    let url = format!("{}{}", TENCENT_URL, resolve_cn_symbol(code, market));
    let body = headers::http_get_gbk(&url, TENCENT_REFERER, source_name, "深度数据").await?;
    let (mut bids, mut asks) = (Vec::new(), Vec::new());

    if let Some((_, data)) = body.lines().find_map(|l| split_js_assignment(l, "v_")) {
        let fields: Vec<&str> = data.split('~').collect();
        if fields.len() >= 29 {
            for (base, out) in [(9, &mut bids), (19, &mut asks)] {
                for i in 0..5 {
                    let pi = base + i * 2;
                    if let (Ok(price), Ok(vol)) =
                        (fields[pi].parse::<f64>(), fields[pi + 1].parse::<u64>())
                    {
                        if price > 0.0 && vol > 0 {
                            out.push(Level { price, volume: super::normalize_volume(vol) });
                        }
                    }
                }
            }
        }
    }
    Ok(Depth { code: code.to_string(), bids, asks })
}

impl TencentAdapter {
    pub fn new() -> Self {
        Self
    }

    fn parse_quote_line(line: &str) -> Option<Quote> {
        let (code_raw, data) = split_js_assignment(line, "v_")?;
        let fields: Vec<&str> = data.split('~').collect();
        if fields.len() < 38 { return None; }

        let price = fields[3].parse::<f64>().unwrap_or(0.0);
        let prev_close = fields[4].parse::<f64>().unwrap_or(0.0);
        // Guard against bogus change when market closed (price=0, prev_close>0)
        let change = if price > 0.0 && prev_close > 0.0 { price - prev_close } else { 0.0 };
        let volume = fields[6].parse::<u64>().unwrap_or(0);
        // Tencent volume is in 手, turnover in 万元 — normalize to 股/元。
        // 科创板例外：成交量已是股，再乘 100 会放大约 100 倍（见 volume_in_shares）。
        let volume_shares = if volume_in_shares(code_raw) {
            volume
        } else {
            super::normalize_volume(volume)
        };
        let turnover = fields[37].parse::<f64>().unwrap_or(0.0);

        Some(Quote {
            code: code_raw.to_string(),
            market: "CN".to_string(),
            name: fields[1].to_string(),
            price,
            // ETF/LOF/可转债最小变动价位 0.001：保留 4 位只压浮点噪声
            change: (change * 10000.0).round() / 10000.0,
            change_pct: fields[32].parse::<f64>().unwrap_or(0.0),
            open: fields[5].parse::<f64>().unwrap_or(0.0),
            high: fields[33].parse::<f64>().unwrap_or(0.0),
            low: fields[34].parse::<f64>().unwrap_or(0.0),
            volume: volume_shares,
            turnover: (super::normalize_turnover(turnover) * 100.0).round() / 100.0,
            turnover_rate: fields.get(38).and_then(|s| s.parse::<f64>().ok()),
            timestamp: chrono::Utc::now().timestamp(),
        })
    }

    fn parse_index_line(line: &str) -> Option<IndexQuote> {
        let (name_raw, data) = split_js_assignment(line, "v_")?;
        let fields: Vec<&str> = data.split('~').collect();
        if fields.len() < 6 { return None; }

        let volume = fields[6].parse::<u64>().unwrap_or(0);
        let turnover = fields.get(7).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
        Some(IndexQuote {
            code: name_raw.to_string(),
            name: fields[1].to_string(),
            price: fields[3].parse::<f64>().unwrap_or(0.0),
            change: fields[4].parse::<f64>().unwrap_or(0.0),
            change_pct: fields[5].parse::<f64>().unwrap_or(0.0),
            volume: super::normalize_volume(volume),
            turnover: super::normalize_turnover(turnover),
        })
    }

    async fn fetch_mkline_bars(
        tc_code: &str,
        span: u32,
        end_date: &str,
        count: u32,
    ) -> Result<Vec<KLineData>, AppError> {
        let url = if end_date.is_empty() {
            format!("https://ifzq.gtimg.cn/appstock/app/kline/mkline?param={tc_code},m{span},,{count}")
        } else {
            format!("https://ifzq.gtimg.cn/appstock/app/kline/mkline?param={tc_code},m{span},,{end_date},{count}")
        };
        let body: serde_json::Value =
            headers::http_get_json(&url, TENCENT_REFERER, "tencent", "分钟K线", None).await?;
        let key = format!("m{span}");
        let lines = body
            .pointer("/data")
            .and_then(|d| d.as_object())
            .and_then(|obj| obj.values().next())
            .and_then(|stock| stock.get(&key))
            .and_then(|arr| arr.as_array())
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        if lines.is_empty() {
            log::warn!("Tencent minute kline empty for code={tc_code} span={span}");
        }
        let in_shares = volume_in_shares(tc_code);
        Ok(lines
            .iter()
            .filter_map(|pt| parse_kline_bar(pt.as_array()?, Some(span), in_shares))
            .collect())
    }

    async fn fetch_fqkline_from_url(
        url: &str,
        tc_code: &str,
        period_param: &str,
    ) -> Result<Vec<KLineData>, AppError> {
        let body: serde_json::Value =
            headers::http_get_json(url, TENCENT_REFERER, "tencent", "K线", None).await?;
        let klines = body
            .pointer("/data")
            .and_then(|d| d.as_object())
            .and_then(|obj| obj.values().next())
            .and_then(|stock| stock.get(&format!("qfq{period_param}")).or_else(|| stock.get(period_param)))
            .and_then(|arr| arr.as_array())
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let in_shares = volume_in_shares(tc_code);
        Ok(klines
            .iter()
            .filter_map(|pt| parse_kline_bar(pt.as_array()?, None, in_shares))
            .collect())
    }
}

#[async_trait]
impl DataSource for TencentAdapter {
    fn name(&self) -> &str { "tencent" }

    fn display_name(&self) -> &str { "主数据源" }

    async fn fetch_realtime(
        &self,
        codes: &[String],
        market: &str,
    ) -> Result<Vec<Quote>, AppError> {
        let joined = codes.iter().map(|c| resolve_cn_symbol(c, market)).collect::<Vec<_>>().join(",");
        let body = headers::http_get_gbk(&format!("{TENCENT_URL}{joined}"), TENCENT_REFERER, "tencent", "").await?;
        Ok(body.lines().filter_map(Self::parse_quote_line).collect())
    }

    async fn fetch_indices(&self) -> Result<Vec<IndexQuote>, AppError> {
        let body = headers::http_get_gbk(&format!("{TENCENT_URL}{INDEX_CODES}"), TENCENT_REFERER, "tencent", "指数").await?;
        Ok(body.lines().filter_map(Self::parse_index_line).collect())
    }

    async fn fetch_minute_data(
        &self,
        code: &str,
        market: &str,
    ) -> Result<Vec<MinuteData>, AppError> {
        let tc_code = resolve_cn_symbol(code, market);
        // 末尾 242 是最近 242 根滚动窗口，盘中会跨交易日；日期由响应时间戳保留，前端切片。
        let bars = Self::fetch_mkline_bars(&tc_code, 1, "", 242).await?;
        Ok(bars
            .into_iter()
            .map(|b| MinuteData {
                time: b.date,
                price: b.close,
                open: b.open,
                high: b.high,
                low: b.low,
                volume: b.volume,
                avg_price: b.open,
                leading_price: None,
            })
            .collect())
    }

    async fn fetch_kline(
        &self,
        code: &str,
        market: &str,
        period: &str,
        end_date: Option<&str>,
        count: Option<u32>,
    ) -> Result<Vec<KLineData>, AppError> {
        let tc_code = resolve_cn_symbol(code, market);

        // 分钟 K 线走 mkline（不复权原始价）；日/周/月走 fqkline（qfq 前复权）。
        if let Some(span) = super::minute_span(period) {
            let end_compact = end_date.map(|d| d.replace('-', "")).unwrap_or_default();
            return Self::fetch_mkline_bars(&tc_code, span, &end_compact, count.unwrap_or(320)).await;
        }

        let period_param = match period {
            "weekly" => "week",
            "monthly" => "month",
            _ => "day",
        };
        let (cnt, end_str) = (count.unwrap_or(200), end_date.unwrap_or(""));
        // 主入口 proxy.finance.qq.com newfqkline，失败或空结果回退 ifzq.gtimg.cn fqkline。
        let urls = [
            format!("https://proxy.finance.qq.com/ifzqgtimg/appstock/app/newfqkline/get?param={tc_code},{period_param},,{end_str},{cnt},qfq"),
            format!("https://ifzq.gtimg.cn/appstock/app/fqkline/get?param={tc_code},{period_param},,{end_str},{cnt},qfq"),
        ];

        let mut last_err = None;
        for (idx, url) in urls.iter().enumerate() {
            match Self::fetch_fqkline_from_url(url, &tc_code, period_param).await {
                Ok(bars) if !bars.is_empty() => return Ok(bars),
                Ok(_) => log::debug!("Tencent kline endpoint #{idx} empty for {tc_code} {period_param}"),
                Err(e) => {
                    log::debug!("Tencent kline endpoint #{idx} failed for {tc_code} {period_param}: {e}");
                    last_err = Some(e);
                }
            }
        }
        if let Some(err) = last_err {
            return Err(err);
        }
        log::warn!("Tencent kline empty for code={tc_code} period={period_param}");
        Ok(vec![])
    }

    async fn fetch_depth(
        &self,
        code: &str,
        market: &str,
    ) -> Result<Depth, AppError> {
        fetch_tencent_depth(code, market, "tencent").await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_quote_line_preserves_exchange_prefix() {
        // Build a minimal 39-field Tencent quote line for sz000852 (石化机械).
        let mut fields: Vec<&str> = vec![
            "51",       // 0  market
            "石化机械", // 1  name
            "000852",   // 2  code
            "6.06",     // 3  price
            "5.51",     // 4  prev_close
            "5.82",     // 5  open
            "581842",   // 6  volume(手)
        ];
        // 7..=31 filler (unused fields)
        for _ in 0..25 {
            fields.push("0");
        }
        fields.push("9.98");  // 32 change_pct
        fields.push("6.06");  // 33 high
        fields.push("5.68");  // 34 low
        fields.push("0");     // 35
        fields.push("0");     // 36
        fields.push("34829"); // 37 turnover(万元)
        fields.push("1.84");  // 38 turnover_rate
        let line = format!("v_sz000852=\"{}\"", fields.join("~"));

        let q = TencentAdapter::parse_quote_line(&line).unwrap();
        assert_eq!(q.code, "sz000852");
        assert_eq!(q.name, "石化机械");
        assert_eq!(q.price, 6.06);
    }

    #[test]
    fn parse_quote_line_keeps_three_decimal_change_for_etf() {
        // ETF 的涨跌额是 0.001 的整数倍；旧实现四舍五入到分会把 0.013 截成 0.01。
        let mut fields: Vec<&str> = vec![
            "51", "科创人工智能ETF广发", "588760", "0.742", "0.729", "0.727", "581842",
        ];
        for _ in 0..25 {
            fields.push("0");
        }
        fields.push("1.78");  // 32 change_pct
        fields.push("0.748"); // 33 high
        fields.push("0.720"); // 34 low
        fields.push("0");     // 35
        fields.push("0");     // 36
        fields.push("34829"); // 37 turnover(万元)
        fields.push("1.84");  // 38 turnover_rate
        let line = format!("v_sh588760=\"{}\"", fields.join("~"));

        let q = TencentAdapter::parse_quote_line(&line).unwrap();
        assert!((q.change - 0.013).abs() < 1e-9, "change = {}", q.change);
    }

    #[test]
    fn parses_kline_bar_minute() {
        let val: serde_json::Value = serde_json::from_str(
            r#"["202606180935","10.00","10.20","10.30","9.90","1500",{},"1530000"]"#,
        )
        .unwrap();
        let out = parse_kline_bar(val.as_array().unwrap(), Some(1), false).unwrap();
        assert_eq!(out.date, "2026-06-18 09:35");
        assert_eq!(out.open, 10.00);
        assert_eq!(out.close, 10.20);
        assert_eq!(out.high, 10.30);
        assert_eq!(out.low, 9.90);
        assert_eq!(out.volume, 150000); // 1500 手 ×100
        assert_eq!(out.turnover, 1530000.0);
    }

    #[test]
    fn parses_kline_bar_minute_turnover_at_index6() {
        // 另一种分钟K格式: index 6 直接是金额字符串, 无空对象 {}
        let val: serde_json::Value = serde_json::from_str(
            r#"["202606180935","10.00","10.20","10.30","9.90","1500","1530000"]"#,
        )
        .unwrap();
        let out = parse_kline_bar(val.as_array().unwrap(), Some(1), false).unwrap();
        assert_eq!(out.date, "2026-06-18 09:35");
        assert_eq!(out.volume, 150000); // 1500 手 ×100
        assert_eq!(out.turnover, 1530000.0);
    }

    #[test]
    fn parses_kline_bar_minute_turnover_at_index7() {
        // 原有格式: index 6 为 {}, index 7 为金额
        let val: serde_json::Value = serde_json::from_str(
            r#"["202606180935","10.00","10.20","10.30","9.90","1500",{},"1530000"]"#,
        )
        .unwrap();
        let out = parse_kline_bar(val.as_array().unwrap(), Some(1), false).unwrap();
        assert_eq!(out.turnover, 1530000.0);
    }

    #[test]
    fn parses_kline_bar_minute_no_turnover() {
        // turnover 缺失: 回退 0
        let val: serde_json::Value = serde_json::from_str(
            r#"["202606180935","10.00","10.20","10.30","9.90","1500"]"#,
        )
        .unwrap();
        let out = parse_kline_bar(val.as_array().unwrap(), Some(1), false).unwrap();
        assert_eq!(out.turnover, 0.0);
    }

    #[test]
    fn volume_in_shares_only_for_star_market() {
        // 科创板（688/689）的成交量已是股；ETF（含科创 588/589）、北交所等仍是手。
        assert!(volume_in_shares("sh688009"));
        assert!(volume_in_shares("sh689009"));
        assert!(volume_in_shares("688009")); // 无交易所前缀
        assert!(!volume_in_shares("sh588000"));
        assert!(!volume_in_shares("sh600519"));
        assert!(!volume_in_shares("sz300750"));
        assert!(!volume_in_shares("bj920001"));
    }

    #[test]
    fn parse_quote_line_does_not_scale_kcb_volume() {
        // 腾讯对科创板个股的字段 6 直接是股：688009 实测 22,501,655，
        // 成交额 116,208,066 元 ÷ 5.16 ≈ 22.5M 股。旧实现统一 ×100 会放大约 100 倍。
        let mut fields: Vec<&str> = vec![
            "1", "中国通号", "688009", "5.16", "5.19", "5.16", "22501655",
        ];
        for _ in 0..25 {
            fields.push("0");
        }
        fields.push("-0.58"); // 32 change_pct
        fields.push("5.20");  // 33 high
        fields.push("5.12");  // 34 low
        fields.push("0");     // 35
        fields.push("0");     // 36
        fields.push("11621"); // 37 turnover(万元)
        fields.push("0.26");  // 38 turnover_rate
        let line = format!("v_sh688009=\"{}\"", fields.join("~"));

        let q = TencentAdapter::parse_quote_line(&line).unwrap();
        assert_eq!(q.volume, 22_501_655);
        assert_eq!(q.turnover, 116_210_000.0);
    }

    #[test]
    fn parses_kline_bar_kcb_volume_already_in_shares() {
        // 科创板 K 线的量字段同样是股（688009 当日 22,573,753），不能再 ×100。
        let val: serde_json::Value = serde_json::from_str(
            r#"["2026-12-07","5.16","5.15","5.20","5.12","22573753"]"#,
        )
        .unwrap();
        let out = parse_kline_bar(val.as_array().unwrap(), None, true).unwrap();
        assert_eq!(out.volume, 22_573_753);
    }

    #[test]
    fn parses_newfqkline_bar_with_turnover_at_index8() {
        // proxy.finance.qq.com newfqkline 标准格式：[date, open, close, high, low, vol(手), {}, rate%, turnover(万元), ""]
        let val: serde_json::Value = serde_json::from_str(
            r#"["2026-12-14","27.18","26.26","27.68","26.00","340472",{},"7.10","91066",""]"#,
        )
        .unwrap();
        let out = parse_kline_bar(val.as_array().unwrap(), None, false).unwrap();
        assert_eq!(out.date, "2026-12-14");
        assert_eq!(out.open, 27.18);
        assert_eq!(out.close, 26.26);
        assert_eq!(out.high, 27.68);
        assert_eq!(out.low, 26.00);
        assert_eq!(out.volume, 34_047_200);
        assert_eq!(out.turnover, 910_660_000.0);
    }

    #[test]
    fn parses_newfqkline_bar_with_ex_dividend_object_and_etf_precision() {
        // 除权日 index 6 为分红对象，不应影响 index 8 成交额解析
        let ex_div: serde_json::Value = serde_json::from_str(
            r#"["2025-12-19","1381.98","1381.98","1384.43","1372.99","26509.00",{"nd":"2025","fh_sh":"239.57"},"0.21","373302.84",""]"#,
        )
        .unwrap();
        let out = parse_kline_bar(ex_div.as_array().unwrap(), None, false).unwrap();
        assert_eq!(out.date, "2025-12-19");
        assert_eq!(out.volume, 2_650_900);
        assert!((out.turnover - 3_733_028_400.0).abs() < 1e-2);

        // ETF 在 newfqkline 中当日保留 3 位小数精度
        let etf: serde_json::Value = serde_json::from_str(
            r#"["2026-12-14","4.070","4.083","4.100","4.070","2741858",{},"0.46","112019",""]"#,
        )
        .unwrap();
        let out_etf = parse_kline_bar(etf.as_array().unwrap(), None, false).unwrap();
        assert_eq!(out_etf.close, 4.083);
        assert_eq!(out_etf.turnover, 1_120_190_000.0);
    }
}
