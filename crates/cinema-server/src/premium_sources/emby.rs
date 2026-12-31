use super::*;

impl PremiumHubManager {
    // ======================== Route C: Emby / Jellyfin Live Search & Direct Stream ========================

    pub async fn probe_emby_endpoint(&self, base_url: &str) -> Result<(String, u32), String> {
        let started = Instant::now();
        let url = format!("{}/System/Info/Public", base_url.trim_end_matches('/'));
        let resp = self
            .http
            .get(&url)
            .timeout(Duration::from_secs(4))
            .send()
            .await
            .map_err(|e| format!("连接媒体服失败: {e}"))?
            .error_for_status()
            .map_err(|e| format!("媒体服返回异常: {e}"))?;
        let val: Value = resp.json().await.map_err(|e| format!("解析媒体服信息失败: {e}"))?;
        let ver = val
            .get("Version")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        Ok((ver, started.elapsed().as_millis() as u32))
    }

    pub async fn search_emby_streams(&self, title: &str) -> Vec<PremiumStreamItem> {
        let servers: Vec<EmbyServerProfile> = self
            .snapshot()
            .emby_servers
            .into_iter()
            .filter(|s| s.enabled && !s.base_url.is_empty() && !s.api_token.is_empty())
            .collect();
        if servers.is_empty() || title.trim().is_empty() {
            return Vec::new();
        }

        let mut futs = Vec::new();
        for srv in servers {
            let http = self.http.clone();
            let q = title.trim().to_string();
            futs.push(async move {
                let mut out = Vec::new();
                let search_url = if srv.user_id.trim().is_empty() {
                    format!(
                        "{}/Items?SearchTerm={}&Recursive=true&IncludeItemTypes=Movie,Episode&Fields=MediaSources&Limit=6&api_key={}",
                        srv.base_url,
                        urlencoding_simple(&q),
                        urlencoding_simple(&srv.api_token)
                    )
                } else {
                    format!(
                        "{}/Users/{}/Items?SearchTerm={}&Recursive=true&IncludeItemTypes=Movie,Episode&Fields=MediaSources&Limit=6&api_key={}",
                        srv.base_url,
                        urlencoding_simple(&srv.user_id),
                        urlencoding_simple(&q),
                        urlencoding_simple(&srv.api_token)
                    )
                };
                let Ok(resp) = http
                    .get(&search_url)
                    .timeout(Duration::from_secs(4))
                    .send()
                    .await
                else {
                    return out;
                };
                let Ok(val) = resp.json::<Value>().await else {
                    return out;
                };
                let Some(items) = val.get("Items").and_then(|v| v.as_array()) else {
                    return out;
                };
                for item in items.iter().take(4) {
                    let Some(item_id) = item.get("Id").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let item_name = item.get("Name").and_then(|v| v.as_str()).unwrap_or(&q);
                    let sources = item
                        .get("MediaSources")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let source_id = sources
                        .first()
                        .and_then(|ms| ms.get("Id").and_then(|v| v.as_str()))
                        .unwrap_or(item_id);
                    let source_name = sources
                        .first()
                        .and_then(|ms| ms.get("Name").and_then(|v| v.as_str()))
                        .unwrap_or(item_name);
                    let (q_tag, q_score) = classify_quality_tag(source_name);
                    let stream_url = format!(
                        "{}/Videos/{}/stream?Static=true&MediaSourceId={}&api_key={}",
                        srv.base_url,
                        urlencoding_simple(item_id),
                        urlencoding_simple(source_id),
                        urlencoding_simple(&srv.api_token)
                    );
                    out.push(PremiumStreamItem {
                        channel: "emby".to_string(),
                        label: format!("{} · {}", srv.name, item_name),
                        quality: format!("{q_tag} · 原盘无水印"),
                        url: stream_url,
                        playable_immediately: true,
                        share_url: None,
                        passcode: None,
                        provider: Some(srv.flavor.clone()),
                        magnet: None,
                        score: 960 + q_score,
                    });
                }
                out
            });
        }

        let mut all = Vec::new();
        for batch in futures_util::future::join_all(futs).await {
            all.extend(batch);
        }
        all
    }

}
