//! 行情域名的地址排序。
//!
//! hyper 的 Happy Eyeballs 只看 TCP 是否连上。东财 `push2` / `push2delay` 的
//! AAAA 能完成 TCP，TLS 握手却被对端掐断；TCP 一成功就不会再试 IPv4，板块榜
//! 于是被降级成空列表，界面显示「暂不可用」。这些域名只要解析出了 A 记录，
//! 就丢掉 AAAA。没有 IPv4 时仍保留 IPv6，避免纯 IPv6 网络直接解析失败。

use std::net::SocketAddr;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};

#[derive(Debug)]
pub(super) struct Ipv4FirstResolver;

impl Resolve for Ipv4FirstResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|err| -> Box<dyn std::error::Error + Send + Sync> { Box::new(err) })?;
            let ordered = order_for_host(&host, addrs.collect());
            Ok(Box::new(ordered.into_iter()) as Addrs)
        })
    }
}

/// `push2` 与 `push2delay`（含编号子域）的 IPv6 会在 TLS 阶段被掐断。
/// `push2ex` 的 IPv6 是通的，不在这里改。
fn prefer_ipv4(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    name == "push2.eastmoney.com"
        || name.ends_with(".push2.eastmoney.com")
        || name == "push2delay.eastmoney.com"
        || name.ends_with(".push2delay.eastmoney.com")
}

fn order_for_host(host: &str, mut addrs: Vec<SocketAddr>) -> Vec<SocketAddr> {
    if prefer_ipv4(host) && addrs.iter().any(SocketAddr::is_ipv4) {
        addrs.retain(SocketAddr::is_ipv4);
    }
    addrs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }
    fn v6(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn push2_clist_hosts_prefer_ipv4() {
        assert!(prefer_ipv4("push2delay.eastmoney.com"));
        assert!(prefer_ipv4("Push2Delay.EastMoney.com."));
        assert!(prefer_ipv4("91.push2delay.eastmoney.com"));
        assert!(prefer_ipv4("push2.eastmoney.com"));
        assert!(prefer_ipv4("82.push2.eastmoney.com"));
    }

    #[test]
    fn other_quote_hosts_keep_system_order() {
        assert!(!prefer_ipv4("push2ex.eastmoney.com"));
        assert!(!prefer_ipv4("push2his.eastmoney.com"));
        assert!(!prefer_ipv4("quote.eastmoney.com"));
        assert!(!prefer_ipv4("qt.gtimg.cn"));
        assert!(!prefer_ipv4("hq.sinajs.cn"));
    }

    #[test]
    fn drops_ipv6_when_an_ipv4_exists() {
        let v6a = v6("[240e::1]:0");
        let v4a = v4("1.2.3.4:0");
        let v6b = v6("[240e::2]:0");
        let v4b = v4("5.6.7.8:0");
        let ordered = order_for_host("push2delay.eastmoney.com", vec![v6a, v4a, v6b, v4b]);
        assert_eq!(ordered, vec![v4a, v4b]);
    }

    #[test]
    fn keeps_ipv6_when_that_is_all_we_have() {
        let v6 = v6("[240e::1]:0");
        let ordered = order_for_host("push2delay.eastmoney.com", vec![v6]);
        assert_eq!(ordered, vec![v6]);
    }

    #[test]
    fn untouched_host_keeps_resolver_order() {
        let v6 = v6("[240e::1]:0");
        let v4 = v4("1.2.3.4:0");
        let ordered = order_for_host("push2ex.eastmoney.com", vec![v6, v4]);
        assert_eq!(ordered, vec![v6, v4]);
    }

    /// 本机复现：AAAA 的 TLS 被掐断时，共享 client 仍能拿到行业榜。
    #[tokio::test]
    #[ignore = "访问东财，只在板块榜再次变空时手动跑"]
    async fn push2delay_clist_returns_boards() {
        let url = "https://push2delay.eastmoney.com/api/qt/clist/get?pn=1&pz=2&po=1&np=1&fltt=2&invt=2&fid=f3&fs=m:90+t:2&fields=f12,f14,f3";
        let resp = crate::datasource::shared_client()
            .get(url)
            .header("Referer", "https://quote.eastmoney.com/")
            .send()
            .await
            .expect("push2delay");
        assert!(resp.status().is_success(), "{}", resp.status());
        let body: serde_json::Value = resp.json().await.expect("json");
        let n = body
            .pointer("/data/diff")
            .and_then(|v| v.as_array())
            .map(|rows| rows.len())
            .unwrap_or(0);
        assert!(n > 0, "{body}");
    }
}
