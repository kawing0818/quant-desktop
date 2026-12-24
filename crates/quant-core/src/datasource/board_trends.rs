//! 财联社当日板块分时。调用方串行访问同一个客户端，跨窗口合并请求。
use super::{
    headers::{http_get_json, CLS_REFERER},
    market_clock::beijing_now,
};
use chrono::{DateTime, Datelike, FixedOffset, Timelike, Weekday};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    time::{Duration, Instant},
};
use tokio::task::JoinSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Board {
    code: String,
    name: String,
    industry: bool,
}
#[derive(Default, Serialize, Deserialize, Clone, PartialEq)]
pub struct Pool {
    day: i64,
    locked: bool,
    #[serde(deserialize_with = "restore_base")]
    base: Vec<Board>,
    hot: Vec<Board>,
    pins: Vec<Board>,
}
fn restore_base<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<Board>, D::Error> {
    let mut base = Vec::<Board>::deserialize(deserializer)?;
    if base.len() == 13 {
        base.drain(5..8);
    }
    Ok(base)
}

// Third field is today's cumulative amount in cache, same-minute delta on the wire.
type Points = Vec<(u32, f64, Option<f64>)>;
type Amounts = BTreeMap<u32, f64>;
#[derive(Serialize)]
struct Curve {
    board: Board,
    points: Points,
    related: bool,
    stale: bool,
}
#[derive(Serialize)]
pub struct Snapshot {
    day: i64,
    curves: Vec<Curve>,
    catalog: Vec<Board>,
    pins: Vec<Board>,
    missing: usize,
    partial: bool,
    active: bool,
}
#[derive(Default)]
pub struct BoardTrends {
    day: i64,
    ranked: Vec<Board>,
    fetched: Option<(i64, Instant)>,
    fresh: bool,
    old_day: bool,
    complete: bool,
    history: HashMap<String, (Instant, Amounts)>,
    lines: HashMap<String, (Instant, Points)>,
    links: HashMap<String, (Instant, Vec<Board>)>,
    streak: HashMap<String, (i64, i64)>,
}

async fn request(url: &str) -> Option<Value> {
    http_get_json(
        url,
        CLS_REFERER,
        "cls",
        "板块走势",
        Some(Duration::from_secs(4)),
    )
    .await
    .ok()
}
async fn quote(path: &str) -> Option<Value> {
    let mut v = request(&format!(
        "https://x-quote.cls.cn/{path}&app=CailianpressWeb&os=web&sv=8.4.6"
    ))
    .await?;
    (v["code"] == 200).then(|| v["data"].take())
}
fn valid_code(code: &str) -> bool {
    code.strip_prefix("cls")
        .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
}
pub fn a_share(code: &str) -> bool {
    code.len() == 8
        && [
            "sh60", "sh68", "sz00", "sz30", "bj43", "bj83", "bj87", "bj88", "bj92",
        ]
        .iter()
        .any(|p| code.starts_with(p))
        && code[2..].bytes().all(|b| b.is_ascii_digit())
}
async fn list(industry: bool) -> (bool, Vec<(Board, f64)>) {
    // page 是累计页数，is_all 表示已经返回完整列表。
    let kind = if industry { "industry" } else { "concept" };
    let Some(d) = quote(&format!(
        "web_quote/plate/plate_list?page=100&rever=1&type={kind}&way=change"
    ))
    .await
    else {
        return (false, vec![]);
    };
    let entries = d["plate_data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let code = v["secu_code"].as_str()?;
            let name = v["secu_name"].as_str()?;
            let change = v["change"].as_f64()?;
            (valid_code(code) && !name.is_empty() && change.abs() < 1.).then(|| {
                (
                    Board {
                        code: code.into(),
                        name: name.into(),
                        industry,
                    },
                    change,
                )
            })
        })
        .collect::<Vec<_>>();
    (d["is_all"] == 1 && !entries.is_empty(), entries)
}

fn associations(catalog: &[Board], industry: &str, detail: &Value) -> Vec<Board> {
    // 公司资料与板块清单的行业口径并非一一对应，优先使用个股直接关联的代码。
    let mut seen = HashSet::new();
    let members: Vec<_> = detail["plate"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let code = p["secu_code"].as_str()?;
            if !seen.insert(code) {
                return None;
            }
            catalog.iter().find(|b| b.code == code)
        })
        .collect();
    let industries: Vec<_> = members.iter().copied().filter(|b| b.industry).collect();
    let primary = industry
        .split('-')
        .rev()
        .find_map(|level| {
            industries
                .iter()
                .copied()
                .find(|b| b.name.trim_end_matches("行业") == level)
        })
        .or_else(|| industries.first().copied())
        .or_else(|| {
            industry.split('-').rev().find_map(|level| {
                catalog
                    .iter()
                    .find(|b| b.industry && b.name.trim_end_matches("行业") == level)
            })
        });
    primary
        .into_iter()
        .chain(members.into_iter().filter(|b| !b.industry).take(3))
        .cloned()
        .collect()
}
async fn related(catalog: &[Board], code: &str) -> Vec<Board> {
    let profile = format!(
        "https://www.cls.cn/729c64f1fd5f64035b9b189c90432560/quote/company_info/{code}.json"
    );
    let path = format!("v2/quote/a/web/stock/detail?secu_code={code}");
    let (info, data) = tokio::join!(request(&profile), quote(&path));
    let info = info.unwrap_or_default();
    let data = data.unwrap_or_default();
    let industry = if info["basic_info"]["SecuCode"] == code {
        info["basic_info"]["IndustryName"].as_str().unwrap_or("")
    } else {
        ""
    };
    associations(
        catalog,
        industry,
        if data["quote"]["secu_code"] == code {
            &data
        } else {
            &Value::Null
        },
    )
}

fn offset(hhmm: u32) -> Option<u32> {
    if hhmm % 100 >= 60 {
        return None;
    }
    match hhmm {
        930..=1130 => Some(hhmm / 100 * 60 + hhmm % 100 - 570),
        1300..=1500 => Some(hhmm / 100 * 60 + hhmm % 100 - 660),
        _ => None,
    }
}
fn parse_line(d: &Value, prev: f64, day: i64, now: u32) -> Points {
    if !prev.is_finite() || prev <= 0. {
        return vec![];
    }
    let mut points = BTreeMap::new();
    for v in d["line"].as_array().into_iter().flatten() {
        if v["date"].as_i64() != Some(day) {
            continue;
        }
        let Some(t) = v["minute"]
            .as_u64()
            .and_then(|x| u32::try_from(x).ok())
            .filter(|&x| x <= now)
            .and_then(offset)
        else {
            continue;
        };
        let Some(px) = v["last_px"].as_f64() else {
            continue;
        };
        let change = (px / prev - 1.) * 100.;
        if change.abs() < 100. {
            points.insert(t, (change, amount(v)));
        }
    }
    points
        .into_iter()
        .map(|(t, (pct, a))| (t, pct, a))
        .collect()
}
fn amount(row: &Value) -> Option<f64> {
    row["business_balance"]
        .as_f64()
        .filter(|a| a.is_finite() && *a >= 0.)
}

fn prior_amounts(history: &Value, daily: &Value, day: i64) -> Amounts {
    let previous = history["date"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .filter(|d| *d < day)
        .max();
    let mut minutes = BTreeMap::new();
    for row in history["line"].as_array().into_iter().flatten() {
        if previous.is_none() || row["date"].as_i64() != previous {
            continue;
        }
        if let Some(t) = row["minute"]
            .as_u64()
            .and_then(|m| u32::try_from(m).ok())
            .and_then(offset)
        {
            minutes.insert(t, amount(row));
        }
    }
    let mut result = Amounts::new();
    let mut sum = 0.;
    for t in 0..240 {
        let Some(Some(a)) = minutes.get(&t) else {
            break;
        };
        if t >= 239 && *a == 0. {
            break;
        }
        sum += a;
        result.insert(t, sum);
    }
    // Historical minute increments can omit the closing auction.
    if let Some(row) = daily
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["date"].as_i64().is_some_and(|d| d < day))
        .max_by_key(|r| r["date"].as_i64())
    {
        if previous.is_some() && row["date"].as_i64() != previous {
            result.clear();
        }
        if let Some(a) = amount(row).filter(|a| *a > 0.) {
            result.insert(240, a);
        }
    }
    result
}

fn with_deltas(points: &Points, history: Option<&Amounts>) -> Points {
    points
        .iter()
        .map(|&(t, pct, current)| (t, pct, current.and_then(|a| Some(a - history?.get(&t)?))))
        .collect()
}

async fn line(code: &str, day: i64, now: u32) -> Option<Points> {
    let basic = quote(&format!("quote/stock/basic?secu_code={code}")).await?;
    if basic["secu_code"] != code {
        return None;
    }
    let prev = basic["preclose_px"].as_f64()?;
    let data = quote(&format!("quote/stock/tline?secu_code={code}")).await?;
    let points = parse_line(&data, prev, day, now);
    // 有明确的旧交易日时，后台降低探测频率。网络失败仍按正常节奏重试。
    (!points.is_empty() || data["line"].as_array()?.last()?["date"].as_i64()? < day)
        .then_some(points)
}
fn unique(items: impl IntoIterator<Item = Board>) -> Vec<Board> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|b| seen.insert(b.code.clone()))
        .collect()
}
impl Pool {
    fn select(&mut self, rank: &[Board], day: i64, locked: bool, reset: bool) {
        if reset || self.day != day || !self.locked {
            self.day = day;
            self.locked = locked;
            self.base = unique(
                rank.iter()
                    .take(5)
                    .chain(rank.iter().rev().take(5))
                    .cloned(),
            );
            self.hot.clear();
        }
    }
    fn observe(&mut self, rank: &[Board], streak: &mut HashMap<String, (i64, i64)>, now: i64) {
        streak.retain(|code, (_, last)| {
            (0..=70).contains(&(now - *last)) && rank.iter().take(5).any(|b| &b.code == code)
        });
        for b in rank.iter().take(5) {
            if self.hot.len() >= 3
                || self
                    .base
                    .iter()
                    .chain(&self.hot)
                    .chain(&self.pins)
                    .any(|old| old.code == b.code)
            {
                continue;
            }
            let (start, last) = streak.entry(b.code.clone()).or_insert((now, now));
            *last = now;
            if now - *start >= 300 {
                self.hot.push(b.clone());
            }
        }
    }
}
// 午间和收盘后，完整的上午或全天数据不需要反复下载。
fn settled(points: &Points, now: u32) -> bool {
    points.last().is_some_and(|p| match now {
        1130..=1259 => p.0 == 120,
        1500.. => p.0 == 240,
        _ => false,
    })
}

async fn sample(day: i64, time: u32, check: bool) -> (bool, Vec<Board>, Option<Points>) {
    let ((a, mut rows), (b, concepts)) = tokio::join!(list(true), list(false));
    rows.extend(concepts);
    rows.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.code.cmp(&b.0.code)));
    let ranked = unique(rows.into_iter().map(|x| x.0));
    let marker = if check && a && b && ranked.len() >= 10 {
        line(&ranked[0].code, day, time).await
    } else {
        None
    };
    (a && b, ranked, marker)
}

impl BoardTrends {
    async fn fill(&mut self, boards: &[Board], now: u32, refresh: bool) {
        let day = self.day;
        let mut jobs = JoinSet::new();
        for b in boards {
            if !valid_code(&b.code)
                || (refresh
                    && self.ranked.first() == Some(b)
                    && self
                        .lines
                        .get(&b.code)
                        .is_some_and(|(ts, _)| self.fetched.is_some_and(|(_, start)| *ts >= start)))
                || (!refresh
                    && self
                        .lines
                        .get(&b.code)
                        .is_some_and(|(ts, p)| settled(p, now) || ts.elapsed().as_secs() < 30))
            {
                continue;
            }
            let code = b.code.clone();
            jobs.spawn(async move {
                let points = line(&code, day, now).await;
                (code, points)
            });
            if jobs.len() >= 6 {
                self.collect(&mut jobs).await;
            }
        }
        while !jobs.is_empty() {
            self.collect(&mut jobs).await;
        }
    }
    async fn collect(&mut self, jobs: &mut JoinSet<(String, Option<Points>)>) {
        if let Some(Ok((code, Some(points)))) = jobs.join_next().await {
            if !points.is_empty() {
                self.lines.insert(code, (Instant::now(), points));
            }
        }
    }

    async fn fill_history(&mut self, boards: &[Board]) {
        let mut jobs = JoinSet::new();
        let day = self.day;
        for board in boards {
            if !self.lines.contains_key(&board.code)
                || self.history.get(&board.code).is_some_and(|(ts, a)| {
                    (a.contains_key(&240) && a.contains_key(&0)) || ts.elapsed().as_secs() < 120
                })
            {
                continue;
            }
            let code = board.code.clone();
            jobs.spawn(async move {
                let history = quote(&format!("quote/stock/tline_history?secu_code={code}"))
                    .await
                    .unwrap_or_default();
                let daily = quote(&format!(
                    "quote/stock/kline?type=fd1&limit=2&secu_code={code}"
                ))
                .await
                .unwrap_or_default();
                (code, prior_amounts(&history, &daily, day))
            });
            if jobs.len() >= 6 {
                if let Some(Ok((code, a))) = jobs.join_next().await {
                    self.history.insert(code, (Instant::now(), a));
                }
            }
        }
        while let Some(job) = jobs.join_next().await {
            if let Ok((code, a)) = job {
                self.history.insert(code, (Instant::now(), a));
            }
        }
    }

    pub fn invalidate_sample(&mut self) {
        self.fetched = None;
        self.streak.clear();
    }

    fn due(&mut self, now: i64, active: bool, background: bool) -> bool {
        let Some((last, instant)) = self.fetched else {
            return true;
        };
        let age = now - last;
        let elapsed = instant.elapsed().as_secs() as i64;
        if age < 0 || (age - elapsed).abs() > 5 {
            self.invalidate_sample();
            self.lines.clear();
            self.old_day = false;
            return true;
        }
        if background && self.old_day && age < 300 {
            return false;
        }
        if active {
            // 盘前、午休或 09:44:59 的缓存不能代替下一时段的首次采样。
            now / 30 != last / 30
        } else {
            age >= if self.complete { 120 } else { 30 }
        }
    }

    fn apply_sample(&mut self, pool: &mut Pool, time: u32, stamp: i64, refresh: bool, fresh: bool) {
        if !self.complete || !fresh {
            self.streak.clear();
            return;
        }
        if refresh || pool.day != self.day || !pool.locked {
            self.streak.clear();
        }
        pool.select(&self.ranked, self.day, time >= 945, refresh);
        if pool.locked && offset(time).is_some() && time != 1130 && time != 1500 {
            pool.observe(&self.ranked, &mut self.streak, stamp);
        } else {
            self.streak.clear();
        }
    }

    pub async fn track(&mut self, pool: &mut Pool) {
        self.update(pool, beijing_now(), true, false, sample).await;
    }

    // 后台和所有窗口共用一次榜单采样。只取榜首一条分时核对日期和进度。
    async fn update<F: std::future::Future<Output = (bool, Vec<Board>, Option<Points>)>>(
        &mut self,
        pool: &mut Pool,
        now: DateTime<FixedOffset>,
        background: bool,
        refresh: bool,
        fetch: impl FnOnce(i64, u32, bool) -> F,
    ) -> (u32, bool, bool) {
        let day = now.format("%Y%m%d").to_string().parse::<i64>().unwrap();
        let time = now.hour() * 100 + now.minute();
        let open = time >= 930 && !matches!(now.weekday(), Weekday::Sat | Weekday::Sun);
        let active = open && ((930..1130).contains(&time) || (1300..1500).contains(&time));
        let state = (time, open, active);
        if self.day != day {
            *self = Self {
                day,
                ..Default::default()
            };
        }
        if !active || time < 945 {
            self.streak.clear();
        }
        if background
            && (!active || time < 945 || (pool.day == day && pool.locked && pool.hot.len() >= 3))
        {
            return state;
        }
        let stamp = now.timestamp();
        if !self.due(stamp, active, background) && !refresh {
            return state;
        }
        self.fetched = Some((stamp, Instant::now()));
        self.old_day = false;

        let check =
            open && (refresh || pool.day != day || !pool.locked || (active && pool.hot.len() < 3));
        let (complete, mut ranked, marker) = fetch(day, time, check).await;
        self.complete = complete && ranked.len() >= 10;
        if !ranked.is_empty() {
            if !self.complete {
                ranked.extend(self.ranked.clone());
            }
            self.ranked = unique(ranked);
        }
        let mut fresh = false;
        if let Some(points) = marker {
            // 09:45 前见到昨日数据也要准时重试首次锁定。
            self.old_day = time >= 945 && points.is_empty();
            if let Some(&(last, _, _)) = points.last() {
                fresh = if active {
                    let minute = offset(time).unwrap();
                    last <= minute && minute - last <= 1
                } else {
                    settled(&points, time)
                };
                self.lines
                    .insert(self.ranked[0].code.clone(), (Instant::now(), points));
            }
        }
        self.fresh = fresh;
        self.apply_sample(pool, time, stamp, refresh, fresh);
        state
    }

    pub async fn snapshot(
        &mut self,
        pool: &mut Pool,
        stock: Option<&str>,
        refresh: bool,
        pin: Option<(String, bool)>,
    ) -> Result<Snapshot, String> {
        let (time, open, active) = self
            .update(pool, beijing_now(), false, refresh, sample)
            .await;
        self.render(pool, stock, refresh, pin, time, open, active)
            .await
    }

    async fn render(
        &mut self,
        pool: &mut Pool,
        stock: Option<&str>,
        refresh: bool,
        pin: Option<(String, bool)>,
        time: u32,
        open: bool,
        active: bool,
    ) -> Result<Snapshot, String> {
        let day = self.day;
        if let Some((code, on)) = pin {
            pool.pins.retain(|b| b.code != code);
            if on {
                let board = self
                    .ranked
                    .iter()
                    .find(|b| b.code == code)
                    .ok_or("板块暂不可用")?;
                pool.pins.push(board.clone());
            }
        }
        let mut links = vec![];
        if let Some(code) = stock.filter(|c| a_share(c)) {
            if let Some((_, v)) = self
                .links
                .get(code)
                .filter(|(ts, _)| ts.elapsed().as_secs() < 1800)
            {
                links = v.clone();
            } else {
                links = related(&self.ranked, code).await;
                if links.iter().any(|b| b.industry)
                    && links.iter().any(|b| !b.industry)
                    && self.complete
                {
                    self.links
                        .insert(code.into(), (Instant::now(), links.clone()));
                }
            }
        }
        let boards = unique(
            pool.pins
                .iter()
                .chain(&links)
                .chain(
                    pool.base
                        .iter()
                        .chain(&pool.hot)
                        .filter(|_| pool.day == day),
                )
                .cloned(),
        );
        if open {
            // 单个超时的源不能让所有窗口一直排队。保留已完成的部分。
            let _ =
                tokio::time::timeout(Duration::from_secs(10), self.fill(&boards, time, refresh))
                    .await;
        }
        if open {
            let _ = tokio::time::timeout(Duration::from_secs(5), self.fill_history(&boards)).await;
        }
        let curves: Vec<_> = boards
            .iter()
            .filter_map(|b| {
                let (ts, points) = self.lines.get(&b.code)?;
                Some(Curve {
                    board: b.clone(),
                    points: with_deltas(points, self.history.get(&b.code).map(|(_, a)| a)),
                    related: links.iter().any(|link| link.code == b.code),
                    stale: !settled(points, time) && ts.elapsed().as_secs() >= 30,
                })
            })
            .collect();
        Ok(Snapshot {
            day,
            missing: boards.len() - curves.len(),
            curves,
            catalog: self.ranked.clone(),
            pins: pool.pins.clone(),
            partial: !self.complete,
            active,
        })
    }
}

// One market sample across accounts. Only users with pins or a manual selection
// need their own pool. Streaks are deliberately not restored across downtime.
#[derive(Default, Serialize, Deserialize, PartialEq, Clone)]
pub struct ServerPools {
    public: Pool,
    users: BTreeMap<i64, Pool>,
}

#[derive(Default)]
pub struct ServerTrends {
    client: BoardTrends,
    streaks: HashMap<i64, HashMap<String, (i64, i64)>>,
}

impl ServerTrends {
    async fn advance(&mut self, pools: &mut ServerPools, background: bool) -> (u32, bool, bool) {
        let now = beijing_now();
        let day = now.format("%Y%m%d").to_string().parse::<i64>().unwrap();
        pools
            .users
            .retain(|_, p| p.day == day || !p.pins.is_empty());
        self.streaks
            .retain(|id, _| pools.users.get(id).is_some_and(|p| p.day == day));
        let prior = self.client.fetched;
        // Keep checking freshness while any personal pool still has hot slots.
        let mut public = pools.public.clone();
        let full = public.day == day && public.locked && public.hot.len() == 3;
        if full
            && pools
                .users
                .values()
                .any(|p| p.day != day || p.hot.len() < 3)
        {
            public.hot.clear();
        }
        let state = self
            .client
            .update(&mut public, now, background, false, |day, time, check| {
                // A cached sample must support a personal reset even after the public pool is full.
                sample(
                    day,
                    time,
                    check
                        || (!background
                            && time >= 930
                            && !matches!(now.weekday(), Weekday::Sat | Weekday::Sun)),
                )
            })
            .await;
        if !full {
            pools.public = public;
        }
        if prior != self.client.fetched {
            if self.client.fresh && self.client.complete {
                for (id, pool) in &mut pools.users {
                    pool.select(&self.client.ranked, day, state.0 >= 945, false);
                    if state.2 && pool.locked {
                        pool.observe(
                            &self.client.ranked,
                            self.streaks.entry(*id).or_default(),
                            now.timestamp(),
                        );
                    }
                }
            } else {
                self.streaks.clear();
            }
        }
        state
    }

    pub async fn track(&mut self, pools: &mut ServerPools) {
        self.advance(pools, true).await;
    }

    fn select_user(&mut self, pools: &ServerPools, id: i64, refresh: bool, time: u32) -> Pool {
        let mut pool = pools.users.get(&id).unwrap_or(&pools.public).clone();
        if refresh && self.client.complete && self.client.fresh {
            pool.select(&self.client.ranked, self.client.day, time >= 945, true);
            self.streaks.remove(&id);
        }
        pool
    }

    pub async fn snapshot(
        &mut self,
        pools: &mut ServerPools,
        id: i64,
        stock: Option<&str>,
        refresh: bool,
        pin: Option<(String, bool)>,
    ) -> Result<Snapshot, String> {
        let (time, open, active) = self.advance(pools, false).await;
        let mut pool = self.select_user(pools, id, refresh, time);
        let save = refresh || pin.is_some();
        let data = self
            .client
            .render(&mut pool, stock, false, pin, time, open, active)
            .await?;
        if save {
            pools.users.insert(id, pool);
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn boards(start: usize) -> Vec<Board> {
        (start..start + 20)
            .map(|i| Board {
                code: format!("cls{i}"),
                name: i.to_string(),
                industry: i % 2 == 0,
            })
            .collect()
    }

    fn at(time: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(&format!("2026-12-24T{time}+08:00")).unwrap()
    }

    async fn no_fetch(_: i64, _: u32, _: bool) -> (bool, Vec<Board>, Option<Points>) {
        panic!("unexpected quote request")
    }

    #[tokio::test]
    async fn folded_lock_shared_with_visible_snapshot_and_restored_after_restart() {
        let mut client = BoardTrends::default();
        let mut pool = Pool::default();
        for t in ["09:29:00", "09:44:59", "11:30:00", "12:59:59", "15:00:00"] {
            client.update(&mut pool, at(t), true, false, no_fetch).await;
        }
        client
            .update(&mut pool, at("09:44:59"), false, false, |_, _, _| async {
                (true, boards(0), Some(vec![(14, 1., None)]))
            })
            .await;
        assert!(!pool.locked);
        client
            .update(&mut pool, at("09:44:59"), false, true, |_, _, _| async {
                (true, boards(0), Some(vec![]))
            })
            .await;
        let start = at("09:45:00");
        client
            .update(
                &mut pool,
                start,
                true,
                false,
                |day, time, check| async move {
                    assert_eq!((day, time, check), (20261224, 945, true));
                    (true, boards(20), Some(vec![(14, 1., None)]))
                },
            )
            .await;
        assert!(pool.locked);
        assert_eq!(pool.base[0], boards(20)[0]);
        assert_eq!(pool.base.len(), 10);
        client
            .update(&mut pool, start, false, false, no_fetch)
            .await;
        let mut pool: Pool = serde_json::from_str(&serde_json::to_string(&pool).unwrap()).unwrap();
        let mut client = BoardTrends::default();
        for i in 1..=11 {
            let now = start + chrono::Duration::seconds(i * 30);
            // 让单调时钟和模拟墙钟同步前进。
            if let Some((_, instant)) = &mut client.fetched {
                *instant -= Duration::from_secs(30);
            }
            client
                .update(&mut pool, now, true, false, |_, time, _| async move {
                    (
                        true,
                        boards(40),
                        Some(vec![(offset(time).unwrap(), 1., None)]),
                    )
                })
                .await;
            assert_eq!(pool.base[0], boards(20)[0]);
            if i < 11 {
                assert!(pool.hot.is_empty());
            }
        }
        assert_eq!(pool.hot, boards(40)[..3]);
        client
            .update(&mut pool, at("10:00:00"), true, false, no_fetch)
            .await;
    }

    #[tokio::test]
    async fn folded_rejects_partial_stale_and_holiday_samples_and_retries_after_write_failure() {
        let mut client = BoardTrends::default();
        let mut pool = Pool::default();
        pool.select(&boards(0), 20261223, true, false);
        pool.pins.push(boards(50)[0].clone());
        let now = at("09:45:00");
        for (complete, marker) in [
            (false, None),
            (true, Some(vec![(10, 1., None)])),
            (true, Some(vec![])),
        ] {
            client
                .update(&mut pool, now, false, true, |_, _, _| async move {
                    (complete, boards(20), marker)
                })
                .await;
            assert_eq!(pool.day, 20261223);
        }
        client.fetched.as_mut().unwrap().1 -= Duration::from_secs(30);
        client
            .update(&mut pool, at("09:45:30"), true, false, no_fetch)
            .await;
        client.invalidate_sample();
        let mut unsaved = pool.clone();
        client
            .update(&mut unsaved, now, true, false, |_, _, _| async {
                (true, boards(20), Some(vec![(15, 1., None)]))
            })
            .await;
        assert!(unsaved.locked && unsaved.day == 20261224);
        client.invalidate_sample();
        client
            .update(&mut pool, now, true, false, |_, _, _| async {
                (true, boards(30), Some(vec![(15, 1., None)]))
            })
            .await;
        assert_eq!(pool.base[0], boards(30)[0]);
        assert_eq!(pool.pins, unsaved.pins);
        client.streak.insert("cls99".into(), (0, 0));
        assert!(client.due(now.timestamp() - 1, true, true));
        assert!(client.streak.is_empty());
    }

    #[test]
    fn intraday_uses_basic_close_and_rejects_other_dates_and_bad_points() {
        let d = json!({"line":[
            {"date":20261224,"minute":930,"last_px":101,"preclose_px":101,"change":0},
            {"date":20261223,"minute":931,"last_px":105},
            {"date":20261224,"minute":932,"last_px":0},
            {"date":20261224,"minute":960,"last_px":120},
            {"date":20261224,"minute":1201,"last_px":107},
            {"date":20261224,"minute":1301,"last_px":98},
            {"date":20261224,"minute":1302,"last_px":9999},
            {"date":20261224,"minute":1500,"last_px":102}
        ]});
        let p = parse_line(&d, 100., 20261224, 1305);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].0, p[1].0), (0, 121));
        assert!((p[0].1 - 1.).abs() < 1e-8 && (p[1].1 + 2.).abs() < 1e-8);
        assert!(parse_line(&d, 0., 20261224, 1500).is_empty());
        assert_eq!(offset(1130), offset(1300));
        assert_eq!(offset(1500), Some(240));
        assert!(settled(&vec![(120, 1., None)], 1200));
        assert!(!settled(&vec![(120, 1., None)], 1301));
        assert!(settled(&vec![(240, 1., None)], 1500));
    }

    #[test]
    fn locked_pool_survives_restore_and_rebuilds_only_on_reset_or_new_day() {
        let mut pool = Pool::default();
        let a = boards(0);
        let b = boards(30);
        pool.pins.push(a[10].clone());
        pool.select(&a, 1, false, false);
        pool.select(&b, 1, true, false);
        assert_eq!(pool.base.len(), 10);
        assert_eq!(&pool.base[..5], &b[..5]);
        assert_eq!(pool.base[5], b[19]);
        let mut restored: Pool =
            serde_json::from_str(&serde_json::to_string(&pool).unwrap()).unwrap();
        restored.select(&a, 1, true, false);
        assert_eq!(restored.base, pool.base);
        restored.select(&a, 1, true, true);
        assert_eq!(restored.base[0], a[0]);
        restored.select(&b, 2, false, false);
        assert_eq!(restored.base, pool.base);
        assert_eq!(restored.pins, pool.pins);
        assert_eq!(unique([a[0].clone(), a[0].clone()]).len(), 1);
    }

    #[test]
    fn previous_friday_increments_and_auction_use_different_sources() {
        let history = json!({"date":[20261217,20261218,20261221],"line":[
            {"date":20261218,"minute":931,"business_balance":20},
            {"date":20261218,"minute":930,"business_balance":10},
            {"date":20261218,"minute":931,"business_balance":25},
            {"date":20261218,"minute":933,"business_balance":80},
            {"date":20261221,"minute":930,"business_balance":99}
        ]});
        let daily = json!([{"date":20261218,"business_balance":500},{"date":20261221,"business_balance":600}]);
        let a = prior_amounts(&history, &daily, 20261221);
        let points = vec![
            (0, 0., Some(15.)),
            (1, 0., Some(30.)),
            (3, 0., Some(90.)),
            (240, 0., Some(600.)),
        ];
        assert_eq!(
            with_deltas(&points, Some(&a))
                .iter()
                .map(|p| p.2)
                .collect::<Vec<_>>(),
            [Some(5.), Some(-5.), None, Some(100.)]
        );
        assert!(!prior_amounts(&history, &Value::Null, 20261221).contains_key(&240));
    }

    #[test]
    fn private_refresh_and_pins_do_not_change_other_users() {
        let mut server = ServerTrends::default();
        server.client.day = 1;
        server.client.fresh = true;
        server.client.complete = true;
        server.client.ranked = boards(40);
        let mut pools = ServerPools::default();
        pools.public.select(&boards(0), 1, true, false);
        let mut mine = server.select_user(&pools, 1, true, 1000);
        mine.pins.push(boards(60)[0].clone());
        pools.users.insert(1, mine);
        let pools: ServerPools = serde_json::from_value(json!(pools)).unwrap();
        assert_eq!(
            server.select_user(&pools, 1, false, 1000).base[0],
            boards(40)[0]
        );
        assert!(server.select_user(&pools, 2, false, 1000) == pools.public);
        assert!(pools.public.pins.is_empty());
        assert_eq!(pools.public.base[0], boards(0)[0]);
    }

    #[test]
    fn migrate_locked_pool_without_reselecting() {
        let rank = boards(0);
        let mut pool = Pool::default();
        pool.select(&rank, 1, true, false);
        pool.hot.push(rank[8].clone());
        pool.pins.push(rank[9].clone());
        let mut old = pool.clone();
        old.base.splice(5..5, rank[5..8].iter().cloned());
        assert!(serde_json::from_value::<Pool>(json!(old)).unwrap() == pool);
    }

    #[test]
    fn hot_requires_continuous_observations_and_caps_at_three() {
        let mut pool = Pool::default();
        let a = boards(0);
        let b = boards(20);
        pool.select(&a, 1, true, false);
        let mut streak = HashMap::new();
        for t in (0..=270).step_by(30) {
            pool.observe(&b, &mut streak, t);
        }
        pool.observe(&a, &mut streak, 300);
        pool.observe(&b, &mut streak, 330);
        pool.observe(&b, &mut streak, 450);
        for t in (6000..=6270).step_by(30) {
            pool.observe(&b, &mut streak, t);
        }
        assert!(pool.hot.is_empty());
        pool.observe(&b, &mut streak, 6300);
        assert_eq!(pool.hot, b[..3]);
        assert_eq!(pool.base[0], a[0]);
    }

    #[test]
    fn related_from_company_and_direct_membership_only() {
        let catalog = boards(0);
        let detail = json!({"plate":[{"secu_code":"cls1"},{"secu_code":"cls1"},{"secu_code":"cls2"},{"secu_code":"cls3"},{"secu_code":"cls5"},{"secu_code":"cls7"}]});
        let related = associations(&catalog, "0-4-other", &detail);
        assert_eq!(related[0].code, "cls2");
        let related = associations(
            &catalog,
            "0-4-other",
            &json!({"plate":[
                {"secu_code":"cls0"},{"secu_code":"cls4"},{"secu_code":"cls1"},
                {"secu_code":"cls1"},{"secu_code":"cls3"},{"secu_code":"cls5"},{"secu_code":"cls7"}
            ]}),
        );
        assert_eq!(
            related.iter().map(|b| b.code.as_str()).collect::<Vec<_>>(),
            ["cls4", "cls1", "cls3", "cls5"]
        );
        assert!(a_share("sz300750"));
        assert!(!a_share("sh000001") && !a_share("sz159915") && !a_share("bj899050"));
    }

    #[tokio::test]
    #[ignore = "需要财联社网络及当日开盘后的行情"]
    async fn live_cls_board_snapshot() {
        let mut client = BoardTrends::default();
        let mut pool = Pool::default();
        let data = client
            .snapshot(&mut pool, Some("sz300750"), false, None)
            .await
            .unwrap();
        println!(
            "day={} catalog={} base={} curves={} missing={}",
            data.day,
            data.catalog.len(),
            pool.base.len(),
            data.curves.len(),
            data.missing
        );
        for c in &data.curves {
            println!(
                "{} {} related={} points={} last={:?}",
                c.board.code,
                c.board.name,
                c.related,
                c.points.len(),
                c.points.last()
            );
        }
        assert!(data.curves.iter().any(|c| c.related && c.board.industry));
        assert!(data.curves.iter().any(|c| c.related && !c.board.industry));
        assert_eq!(pool.base.len(), 10);
    }
}
