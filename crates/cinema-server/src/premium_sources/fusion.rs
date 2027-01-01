use super::*;

impl PremiumHubManager {
    // ======================== Unified Cross-Channel 4K Stream Fusion ========================

    /// Resolves a title to an IMDb ID (`tt...`) via Stremio's free official Cinemeta catalog (cached 1h),
    /// so Stremio addons (Torrentio / MediaFusion / Comet) automatically work for EVERY Douban/VOD title!
    async fn resolve_imdb_id_for_title(&self, title: &str, kind: &str) -> Option<String> {
        let clean = normalize_search_title(title);
        if clean.is_empty() {
            return None;
        }
        let stremio_type = match kind {
            "series" | "anime" | "variety" => "series",
            _ => "movie",
        };
        let key = format!("{}:{}", stremio_type, clean.to_ascii_lowercase());
        if let Ok(cache) = self.imdb_cache.read() {
            if let Some((ts, cached)) = cache.get(&key) {
                if ts.elapsed() < Duration::from_secs(3600) {
                    return cached.clone();
                }
            }
        }
        let url = format!(
            "https://v3-cinemeta.strem.io/catalog/{}/top/search={}.json",
            stremio_type,
            urlencoding_simple(&clean)
        );
        let found = match self.http.get(&url).timeout(Duration::from_secs(4)).send().await {
            Ok(resp) if resp.status().is_success() => resp
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| {
                    v.get("metas")
                        .and_then(|m| m.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|first| first.get("imdb_id").or_else(|| first.get("id")))
                        .and_then(|id| id.as_str())
                        .filter(|s| s.starts_with("tt"))
                        .map(|s| s.to_string())
                }),
            _ => None,
        };
        if let Ok(mut cache) = self.imdb_cache.write() {
            if cache.len() > 200 {
                cache.clear();
            }
            cache.insert(key, (Instant::now(), found.clone()));
        }
        found
    }

    /// Scrapes poster, backdrop, rating, year, genres & synopsis for a title via Douban Suggest + Cinemeta (1h cached).
    pub async fn scrape_title_metadata(&self, raw_title: &str) -> Option<ScrapedMediaMeta> {
        let clean = extract_clean_media_title(raw_title);
        if clean.is_empty() {
            return None;
        }
        let cache_key = clean.to_ascii_lowercase();
        if let Ok(cache) = self.meta_cache.read() {
            if let Some((ts, cached)) = cache.get(&cache_key) {
                if ts.elapsed() < Duration::from_secs(3600) {
                    return cached.clone();
                }
            }
        }

        let is_unexpected_sequel = |query: &str, title: &str| -> bool {
            let ql = query.to_ascii_lowercase();
            let tl = title.to_ascii_lowercase();
            let q_has_seq = ["第二季", "第三季", "第四季", "第2季", "第3季", "第2期", "第3期", "season 2", "season 3", "2nd season", "part 2", "特别版", "剧场版"]
                .iter()
                .any(|k| ql.contains(k));
            if q_has_seq {
                return false;
            }
            ["第二季", "第三季", "第四季", "第2季", "第3季", "第2期", "第3期", "season 2", "season 3", "2nd season", "特别版"]
                .iter()
                .any(|k| tl.contains(k))
        };
        let cinemeta_title_relevant = |query: &str, candidate: &str| -> bool {
            let norm = |s: &str| -> Vec<String> {
                s.to_ascii_lowercase()
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .filter(|w| w.len() >= 2 && !matches!(*w, "the" | "and" | "of" | "to" | "in" | "on" | "at" | "for" | "no" | "wa" | "ga"))
                    .map(ToString::to_string)
                    .collect()
            };
            let q_has_cjk = query.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
            if q_has_cjk {
                return true;
            }
            let qw = norm(query);
            let cw = norm(candidate);
            if qw.is_empty() || cw.is_empty() {
                return false;
            }
            let matched: Vec<&String> = qw.iter().filter(|w| cw.contains(*w)).collect();
            let ratio = matched.len() as f32 / qw.len() as f32;
            if ratio >= 0.75 {
                return true;
            }
            // Allow Japanese romaji -> English localized titles when sharing a distinctive proper noun (e.g. "Sousou no Frieren" -> "Frieren: Beyond Journey's End")
            matched.iter().any(|w| {
                w.len() >= 7
                    && !matches!(
                        w.as_str(),
                        "family" | "holiday" | "wedding" | "birthday" | "summer" | "winter" | "morning" | "evening" | "special" | "episode" | "project" | "company" | "journey" | "stories" | "history" | "picture" | "footage" | "private" | "capture" | "america" | "english" | "chinese"
                    )
            })
        };

        let enc = urlencoding_simple(&clean);
        let douban_fut = async {
            let url = format!("https://movie.douban.com/j/subject_suggest?q={enc}");
            let resp = self
                .http
                .get(&url)
                .header("Referer", "https://movie.douban.com/")
                .timeout(Duration::from_millis(3200))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let arr: Value = resp.json().await.ok()?;
            let items = arr.as_array()?;
            let first = items
                .iter()
                .find(|it| {
                    let t = it.get("title").and_then(|v| v.as_str()).unwrap_or("");
                    !t.is_empty() && !is_unexpected_sequel(&clean, t)
                })
                .or_else(|| items.first())?
                .clone();
            let title = first.get("title").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            let img = first
                .get("img")
                .and_then(|v| v.as_str())
                .filter(|s| s.starts_with("http"))
                .map(ToString::to_string);
            let year = first
                .get("year")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let sub = first
                .get("sub_title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let kind = match first.get("type").and_then(|v| v.as_str()).unwrap_or("movie") {
                "tv" => "series",
                _ => "movie",
            }
            .to_string();
            Some((title, img, year, sub, kind))
        };

        // Bangumi excels at resolving English/Romaji anime & donghua scene filenames (e.g. "Renegade Immortal" -> "仙逆")
        let bangumi_fut = async {
            let url = format!("https://api.bgm.tv/search/subject/{enc}?responseGroup=small&max_results=5");
            let resp = self
                .http
                .get(&url)
                .header("User-Agent", "BiroCinema/1.0 (https://github.com/Bireo/Biro)")
                .timeout(Duration::from_millis(3200))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let v: Value = resp.json().await.ok()?;
            let list = v.get("list")?.as_array()?;
            // Strictly accept video subjects only (type 2 = anime, type 6 = live-action); never books/music/games!
            let video_items: Vec<&Value> = list
                .iter()
                .filter(|it| matches!(it.get("type").and_then(|x| x.as_u64()), Some(2 | 6)))
                .collect();
            let picked = video_items
                .iter()
                .copied()
                .find(|it| {
                    let cn = it.get("name_cn").and_then(|x| x.as_str()).unwrap_or("");
                    let orig = it.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    !is_unexpected_sequel(&clean, cn) && !is_unexpected_sequel(&clean, orig)
                })
                .or_else(|| video_items.first().copied())?;
            let name_cn = picked.get("name_cn").and_then(|x| x.as_str()).unwrap_or("").trim();
            let name_orig = picked.get("name").and_then(|x| x.as_str()).unwrap_or("").trim();
            let title = if !name_cn.is_empty() {
                name_cn.to_string()
            } else {
                name_orig.to_string()
            };
            if title.is_empty() {
                return None;
            }
            let img = picked
                .pointer("/images/large")
                .or_else(|| picked.pointer("/images/common"))
                .and_then(|x| x.as_str())
                .filter(|s| s.starts_with("http"))
                .map(|s| s.replacen("http://", "https://", 1));
            let bgm_type = picked.get("type").and_then(|x| x.as_u64()).unwrap_or(2);
            let kind = if bgm_type == 2 { "anime" } else { "series" }.to_string();
            let air_year = picked
                .get("air_date")
                .and_then(|x| x.as_str())
                .filter(|s| s.len() >= 4)
                .map(|s| s[..4].to_string());
            Some((title, img, air_year, kind))
        };

        let cinemeta_fut = async {
            for stype in ["series", "movie"] {
                let url = format!("https://v3-cinemeta.strem.io/catalog/{stype}/top/search={enc}.json");
                let Ok(resp) = self.http.get(&url).timeout(Duration::from_millis(3200)).send().await else {
                    continue;
                };
                if !resp.status().is_success() {
                    continue;
                }
                let Ok(v) = resp.json::<Value>().await else {
                    continue;
                };
                let Some(first) = v.get("metas").and_then(|m| m.as_array()).and_then(|a| {
                    a.iter().take(3).find(|m| {
                        let name = m.get("name").and_then(|x| x.as_str()).unwrap_or("");
                        cinemeta_title_relevant(&clean, name)
                    })
                }) else {
                    continue;
                };
                let title = first.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                let poster = first
                    .get("poster")
                    .and_then(|x| x.as_str())
                    .filter(|s| s.starts_with("http"))
                    .map(ToString::to_string);
                let backdrop = first
                    .get("background")
                    .and_then(|x| x.as_str())
                    .filter(|s| s.starts_with("http"))
                    .map(ToString::to_string);
                let rating = first
                    .get("imdbRating")
                    .and_then(|x| x.as_str())
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|&r| r > 0.0 && r <= 10.0);
                let year = first
                    .get("releaseInfo")
                    .and_then(|x| x.as_str())
                    .map(|s| s.chars().take(4).collect::<String>())
                    .filter(|s| s.len() == 4);
                let genres: Vec<String> = first
                    .get("genres")
                    .and_then(|x| x.as_array())
                    .map(|a| a.iter().filter_map(|g| g.as_str().map(ToString::to_string)).take(3).collect())
                    .unwrap_or_default();
                let overview = first
                    .get("description")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let imdb_id = first
                    .get("imdb_id")
                    .or_else(|| first.get("id"))
                    .and_then(|x| x.as_str())
                    .filter(|s| s.starts_with("tt"))
                    .map(ToString::to_string);
                return Some(ScrapedMediaMeta {
                    title,
                    poster_url: poster,
                    backdrop_url: backdrop,
                    rating,
                    year,
                    genres,
                    overview,
                    kind: if stype == "series" { "series".into() } else { "movie".into() },
                    imdb_id,
                });
            }
            None
        };

        let (db, bgm, cm) = tokio::join!(douban_fut, bangumi_fut, cinemeta_fut);
        let mut merged = match (db, cm) {
            (Some((db_title, db_img, db_year, db_sub, db_kind)), Some(mut cm_meta)) => {
                if !db_title.is_empty() {
                    cm_meta.title = db_title;
                }
                if cm_meta.poster_url.is_none() || db_img.is_some() {
                    cm_meta.poster_url = db_img.or(cm_meta.poster_url);
                }
                if cm_meta.year.is_none() {
                    cm_meta.year = db_year;
                }
                if cm_meta.overview.is_empty() && !db_sub.is_empty() {
                    cm_meta.overview = format!("别名 / 原名：{db_sub}");
                }
                if cm_meta.kind == "movie" && db_kind == "series" {
                    cm_meta.kind = db_kind;
                }
                Some(cm_meta)
            }
            (Some((db_title, db_img, db_year, db_sub, db_kind)), None) => Some(ScrapedMediaMeta {
                title: if db_title.is_empty() { clean.clone() } else { db_title },
                poster_url: db_img,
                backdrop_url: None,
                rating: None,
                year: db_year,
                genres: Vec::new(),
                overview: if db_sub.is_empty() {
                    String::new()
                } else {
                    format!("原名：{db_sub}")
                },
                kind: db_kind,
                imdb_id: None,
            }),
            (None, Some(cm_meta)) => Some(cm_meta),
            (None, None) => None,
        };

        // Fuse Bangumi Chinese title + cover art when Douban missed an English/Romaji title (e.g. Renegade Immortal -> 仙逆)
        if let Some((bgm_title, bgm_img, bgm_year, bgm_kind)) = bgm {
            let bgm_has_cjk = bgm_title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
            match merged.as_mut() {
                Some(m) => {
                    let cur_has_cjk = m.title.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
                    if !cur_has_cjk && bgm_has_cjk {
                        m.title = bgm_title;
                        m.kind = bgm_kind;
                    }
                    if m.poster_url.is_none() {
                        m.poster_url = bgm_img;
                    }
                    if m.year.is_none() {
                        m.year = bgm_year;
                    }
                }
                None => {
                    merged = Some(ScrapedMediaMeta {
                        title: bgm_title,
                        poster_url: bgm_img,
                        backdrop_url: None,
                        rating: None,
                        year: bgm_year,
                        genres: Vec::new(),
                        overview: String::new(),
                        kind: bgm_kind,
                        imdb_id: None,
                    });
                }
            }
        }

        if let Ok(mut cache) = self.meta_cache.write() {
            if cache.len() > 256 {
                cache.clear();
            }
            cache.insert(cache_key, (Instant::now(), merged.clone()));
        }
        merged
    }

    /// Universal metadata parser & auto-scraper for ANY media source (PanSou cloud share, Magnet/Stremio,
    /// Emby/Jellyfin, WebDAV/AList, local files, or VOD) while preserving all source/resolution/HDR/codec badges.
    pub async fn resolve_universal_media(
        &self,
        input: &ResolveMediaInput,
        catalog_hint: Option<&WebMediaCard>,
    ) -> ResolvedMediaMeta {
        let primary_raw = if !input.file_name.trim().is_empty() {
            input.file_name.trim()
        } else if !input.raw_title.trim().is_empty() {
            input.raw_title.trim()
        } else {
            input.share_title.trim()
        };
        let combined_raw = [
            input.share_title.trim(),
            input.raw_title.trim(),
            input.file_name.trim(),
            input.quality_hint.trim(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

        let parsed_file = parse_media_filename(primary_raw);
        let parsed_share = if !input.share_title.trim().is_empty() {
            Some(parse_media_filename(input.share_title.trim()))
        } else {
            None
        };
        let parsed_raw = if !input.raw_title.trim().is_empty() && input.raw_title.trim() != primary_raw {
            Some(parse_media_filename(input.raw_title.trim()))
        } else {
            None
        };

        // Pick best clean title candidate (prefer CJK clean title if available, else English scene title)
        let mut candidates: Vec<String> = Vec::new();
        for src in [
            input.share_title.trim(),
            input.raw_title.trim(),
            input.file_name.trim(),
        ] {
            if !src.is_empty() {
                let c = extract_clean_media_title(src);
                if !c.is_empty() && !candidates.iter().any(|x| x.eq_ignore_ascii_case(&c)) {
                    candidates.push(c);
                }
            }
        }
        if !parsed_file.clean_title.is_empty()
            && !candidates.iter().any(|x| x.eq_ignore_ascii_case(&parsed_file.clean_title))
        {
            candidates.push(parsed_file.clean_title.clone());
        }

        let best_query = candidates
            .iter()
            .find(|c| c.chars().any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch)))
            .or_else(|| candidates.first())
            .cloned()
            .unwrap_or_else(|| primary_raw.to_string());

        let original_en = candidates
            .iter()
            .find(|c| !c.chars().any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch)))
            .cloned();

        let season = parsed_file
            .season
            .or_else(|| parsed_raw.as_ref().and_then(|p| p.season))
            .or_else(|| parsed_share.as_ref().and_then(|p| p.season));
        let episode = parsed_file
            .episode
            .or_else(|| parsed_raw.as_ref().and_then(|p| p.episode))
            .or_else(|| parsed_share.as_ref().and_then(|p| p.episode));
        let episode_label = if let Some(ep) = episode {
            if let Some(s) = season {
                if s > 1 {
                    format!("第{s}季 第{ep}集")
                } else {
                    format!("第{ep}集")
                }
            } else {
                format!("第{ep}集")
            }
        } else {
            extract_episode_span_badge(&combined_raw).unwrap_or_default()
        };

        let mut year = parsed_file
            .year
            .or_else(|| parsed_raw.as_ref().and_then(|p| p.year))
            .or_else(|| parsed_share.as_ref().and_then(|p| p.year))
            .map(|y| y.to_string());

        let mut kind = match parsed_file.inferred_kind {
            MediaKind::Anime => "anime",
            MediaKind::Series => "series",
            MediaKind::Variety => "variety",
            _ => "movie",
        }
        .to_string();

        // Build preserved source label, quality tag, and concise technical badges
        let source_label = infer_source_label(&input.source_kind, &input.provider, &input.id, &input.url);
        let (quality_tag, spec_badges) =
            extract_preserved_spec_badges(&combined_raw, &parsed_file.specs, &source_label);

        let mut title = best_query.clone();
        let mut poster_url: Option<String> = None;
        let mut backdrop_url: Option<String> = None;
        let mut rating: Option<f32> = None;
        let mut genres: Vec<String> = Vec::new();
        let mut overview = String::new();
        let mut imdb_id: Option<String> = None;
        let mut matched_card_id: Option<String> = None;

        if let Some(c) = catalog_hint {
            if !c.title.trim().is_empty() {
                title = c.title.clone();
            }
            poster_url = c.poster_url.clone();
            backdrop_url = c.backdrop_url.clone();
            rating = c.rating;
            if c.year.is_some() {
                year = c.year.clone();
            }
            genres = c.genres.clone();
            overview = c.overview.clone();
            kind = c.kind.clone();
            matched_card_id = Some(c.id.clone());
        }

        // Scrape online metadata whenever poster/backdrop or CJK title is still missing
        let needs_scrape = poster_url.is_none()
            || backdrop_url.is_none()
            || !title.chars().any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch));
        if needs_scrape && !best_query.trim().is_empty() {
            if let Some(sc) = self.scrape_title_metadata(&best_query).await {
                let sc_has_cjk = sc.title.chars().any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch));
                let cur_has_cjk = title.chars().any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch));
                if !sc.title.is_empty() && (matched_card_id.is_none() || (!cur_has_cjk && sc_has_cjk)) {
                    title = sc.title;
                }
                if poster_url.is_none() {
                    poster_url = sc.poster_url;
                }
                if backdrop_url.is_none() {
                    backdrop_url = sc.backdrop_url;
                }
                if rating.is_none() {
                    rating = sc.rating;
                }
                if year.is_none() {
                    year = sc.year;
                }
                if genres.is_empty() {
                    genres = sc.genres;
                }
                if overview.is_empty() {
                    overview = sc.overview;
                }
                if imdb_id.is_none() {
                    imdb_id = sc.imdb_id;
                }
                if kind == "movie" && sc.kind != "movie" {
                    kind = sc.kind;
                }
            }
        }

        if backdrop_url.is_none() {
            backdrop_url = poster_url.clone();
        }

        ResolvedMediaMeta {
            title,
            original_title: original_en,
            raw_name: primary_raw.to_string(),
            kind,
            year,
            season,
            episode,
            episode_label,
            poster_url,
            backdrop_url,
            rating,
            genres,
            overview,
            imdb_id,
            matched_card_id,
            source_label,
            quality_tag,
            spec_badges,
        }
    }

    /// Automatically scrapes & fuses real posters, clean titles, ratings, years, genres, synopses & rankings
    /// onto every PanSou / Emby / Stremio Hub search hit, matching existing VOD/Douban cards first (0ms)
    /// and falling back to Douban Suggest + Cinemeta when needed.
    pub async fn enrich_hub_search_with_metadata(
        &self,
        query: &str,
        results: &mut [WebMediaCard],
        hub: &mut Value,
    ) {
        let q_clean = extract_clean_media_title(query);
        let q_low = q_clean.to_ascii_lowercase();

        // Find best primary card from existing VOD/Douban results for instant 0ms metadata fusion
        let find_card_match = |clean_name: &str, cards: &[WebMediaCard]| -> Option<usize> {
            let needle = clean_name.to_ascii_lowercase();
            if needle.is_empty() {
                return None;
            }
            // Exact normalized match first
            if let Some((idx, _)) = cards.iter().enumerate().find(|(_, c)| {
                let ct = normalize_search_title(&c.title).to_ascii_lowercase();
                ct == needle || c.title.to_ascii_lowercase() == needle
            }) {
                return Some(idx);
            }
            // Substring match weighted by rating & poster presence
            cards
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    let ct = normalize_search_title(&c.title).to_ascii_lowercase();
                    (!ct.is_empty() && (ct.contains(&needle) || needle.contains(&ct)))
                        || c.original_title
                            .as_deref()
                            .map(|o| o.to_ascii_lowercase().contains(&needle))
                            .unwrap_or(false)
                })
                .max_by(|(_, a), (_, b)| {
                    let sa = (if a.poster_url.is_some() { 20 } else { 0 })
                        + (a.rating.unwrap_or(0.0) * 10.0) as i32
                        + (if a.overview.chars().count() > 16 { 10 } else { 0 });
                    let sb = (if b.poster_url.is_some() { 20 } else { 0 })
                        + (b.rating.unwrap_or(0.0) * 10.0) as i32
                        + (if b.overview.chars().count() > 16 { 10 } else { 0 });
                    sa.cmp(&sb)
                })
                .map(|(i, _)| i)
        };

        // Scrape fallback metadata for the search query itself if no VOD card has poster/overview
        let primary_card_idx = find_card_match(&q_clean, results);
        let need_query_scrape = primary_card_idx
            .map(|i| results[i].poster_url.is_none() || results[i].overview.trim().is_empty())
            .unwrap_or(true);
        let query_scraped = if need_query_scrape && !q_clean.is_empty() {
            tokio::time::timeout(Duration::from_millis(2600), self.scrape_title_metadata(&q_clean))
                .await
                .ok()
                .flatten()
        } else {
            None
        };

        // Collect any distinct unmatched Hub titles (up to 3) to scrape concurrently
        let mut extra_titles: Vec<String> = Vec::new();
        let mut seen_t: HashSet<String> = HashSet::new();
        seen_t.insert(q_low.clone());
        if let Some(arr) = hub.get("pansou_hits").and_then(|v| v.as_array()) {
            for h in arr.iter().take(12) {
                let raw = h.get("title").and_then(|v| v.as_str()).unwrap_or("");
                let ct = extract_clean_media_title(raw);
                let cl = ct.to_ascii_lowercase();
                if !cl.is_empty()
                    && !seen_t.contains(&cl)
                    && find_card_match(&ct, results).is_none()
                    && extra_titles.len() < 3
                {
                    seen_t.insert(cl);
                    extra_titles.push(ct);
                }
            }
        }
        let mut extra_map: HashMap<String, ScrapedMediaMeta> = HashMap::new();
        if !extra_titles.is_empty() {
            let futs = extra_titles.into_iter().map(|t| async move {
                let meta = tokio::time::timeout(
                    Duration::from_millis(2600),
                    self.scrape_title_metadata(&t),
                )
                .await
                .ok()
                .flatten();
                (t.to_ascii_lowercase(), meta)
            });
            for (k, m) in futures_util::future::join_all(futs).await {
                if let Some(meta) = m {
                    extra_map.insert(k, meta);
                }
            }
        }

        let mut has_pansou = false;
        let mut has_magnet = false;
        let mut has_emby = false;

        let apply_meta = |obj: &mut serde_json::Map<String, Value>,
                          raw_title: &str,
                          rank: usize,
                          fallback_desc: &str| {
            let clean = extract_clean_media_title(raw_title);
            let clean_low = clean.to_ascii_lowercase();
            let ep_badge = extract_episode_span_badge(raw_title);
            let matched_idx = find_card_match(&clean, results).or(primary_card_idx);

            let mut display_title = if clean.is_empty() {
                q_clean.clone()
            } else {
                clean.clone()
            };
            let mut poster_url: Option<String> = None;
            let mut backdrop_url: Option<String> = None;
            let mut rating: Option<f32> = None;
            let mut year: Option<String> = None;
            let mut genres: Vec<String> = Vec::new();
            let mut overview = String::new();
            let mut matched_card_id: Option<String> = None;
            let mut matched_kind: Option<String> = None;

            if let Some(idx) = matched_idx {
                let c = &results[idx];
                if !c.title.trim().is_empty() {
                    display_title = c.title.clone();
                }
                poster_url = c.poster_url.clone();
                backdrop_url = c.backdrop_url.clone();
                rating = c.rating;
                year = c.year.clone();
                genres = c.genres.clone();
                overview = c.overview.clone();
                matched_card_id = Some(c.id.clone());
                matched_kind = Some(c.kind.clone());
            }

            let scraped = extra_map.get(&clean_low).or(query_scraped.as_ref());
            if let Some(sc) = scraped {
                if (matched_idx.is_none() || display_title.is_empty()) && !sc.title.is_empty() {
                    display_title = sc.title.clone();
                }
                if poster_url.is_none() {
                    poster_url = sc.poster_url.clone();
                }
                if backdrop_url.is_none() {
                    backdrop_url = sc.backdrop_url.clone();
                }
                if rating.is_none() {
                    rating = sc.rating;
                }
                if year.is_none() {
                    year = sc.year.clone();
                }
                if genres.is_empty() {
                    genres = sc.genres.clone();
                }
                if overview.trim().is_empty() && !sc.overview.trim().is_empty() {
                    overview = sc.overview.clone();
                }
                if matched_kind.is_none() {
                    matched_kind = Some(sc.kind.clone());
                }
            }

            if overview.trim().is_empty() {
                overview = fallback_desc.to_string();
            }

            obj.insert("display_title".into(), json!(display_title));
            obj.insert("rank".into(), json!(rank));
            if let Some(p) = poster_url {
                obj.insert("poster_url".into(), json!(p));
            }
            if let Some(b) = backdrop_url {
                obj.insert("backdrop_url".into(), json!(b));
            }
            if let Some(r) = rating {
                obj.insert("rating".into(), json!(r));
            }
            if let Some(y) = year {
                obj.insert("year".into(), json!(y));
            }
            if !genres.is_empty() {
                obj.insert("genres".into(), json!(genres));
            }
            obj.insert("overview".into(), json!(overview));
            if let Some(ep) = ep_badge {
                obj.insert("resource_badge".into(), json!(ep));
            }
            if let Some(cid) = matched_card_id {
                obj.insert("matched_card_id".into(), json!(cid));
            }
            if let Some(mk) = matched_kind {
                obj.insert("matched_kind".into(), json!(mk));
            }
        };

        if let Some(arr) = hub.get_mut("pansou_hits").and_then(|v| v.as_array_mut()) {
            has_pansou = !arr.is_empty();
            for (idx, item) in arr.iter_mut().enumerate() {
                if let Some(obj) = item.as_object_mut() {
                    let raw = obj.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let prov = obj.get("provider").and_then(|v| v.as_str()).unwrap_or("quark").to_string();
                    let qtag = obj.get("quality_tag").and_then(|v| v.as_str()).unwrap_or("4K HDR").to_string();
                    let fb = format!("{} {} 零水印原画通道 · 免囤片临时转存直连，停播自动清理。", provider_cn_name(&prov), qtag);
                    apply_meta(obj, &raw, idx + 1, &fb);
                }
            }
        }

        if let Some(arr) = hub.get_mut("emby_items").and_then(|v| v.as_array_mut()) {
            has_emby = !arr.is_empty();
            for (idx, item) in arr.iter_mut().enumerate() {
                if let Some(obj) = item.as_object_mut() {
                    let raw = obj.get("label").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    apply_meta(obj, &raw, idx + 1, "Emby / Jellyfin 私人媒体服原画直出，无水印无压缩。");
                }
            }
        }

        if let Some(arr) = hub.get_mut("magnet_hits").and_then(|v| v.as_array_mut()) {
            has_magnet = !arr.is_empty();
            for (idx, item) in arr.iter_mut().enumerate() {
                if let Some(obj) = item.as_object_mut() {
                    let url_empty = obj
                        .get("url")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(true);
                    if url_empty {
                        if let Some(mag) = obj
                            .get("magnet")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            obj.insert(
                                "url".to_string(),
                                json!(format!("biro-hub://magnet?magnet={}", urlencoding_simple(mag))),
                            );
                        }
                    }
                    let raw = obj.get("label").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let qtag = obj.get("quality").and_then(|v| v.as_str()).unwrap_or("4K 原盘").to_string();
                    let fb = format!("Stremio {} 零水印原盘流 · 自动唤醒本机 rqbit 边下边播，停播自动清理。", qtag);
                    apply_meta(obj, &raw, idx + 1, &fb);
                }
            }
        }

        // Badge the primary matching VOD card(s) so the main result list immediately shows 4K Hub readiness!
        if let Some(idx) = primary_card_idx {
            let card = &mut results[idx];
            if has_emby && !card.badges.iter().any(|b| b.contains("媒体服")) {
                card.badges.push("媒体服原画".into());
            }
            if has_pansou && !card.badges.iter().any(|b| b.contains("4K 网盘")) {
                card.badges.push("4K 网盘".into());
            }
            if has_magnet && !card.badges.iter().any(|b| b.contains("4K 磁力")) {
                card.badges.push("4K 磁力".into());
            }
        }
    }

    /// Concurrently searches ALL configured 4K Hub channels (PanSou + Emby/Jellyfin + Stremio/rqbit)
    /// for Global Search so zero resources are ever missed — even channels configured later auto-activate!
    pub async fn search_all_channels(&self, query: &str) -> Value {
        let cfg = self.snapshot();
        let pansou_configured = !cfg.pansou.api_url.trim().is_empty();
        let pansou_enabled = cfg.pansou.enabled;
        let bound_drives_count = cfg
            .pansou
            .drives
            .iter()
            .filter(|d| d.enabled && (!d.credential.trim().is_empty() || d.provider == "openlist"))
            .count();
        let has_bound_drives = bound_drives_count > 0;
        let kw = query.trim();
        if kw.is_empty() {
            return json!({
                "pansou_hits": [],
                "emby_items": [],
                "magnet_hits": [],
                "channels_active": [],
                "pansou_status": if pansou_enabled && pansou_configured { "empty" } else { "disabled" },
                "pansou_error": Value::Null,
                "pansou_configured": pansou_configured,
                "pansou_enabled": pansou_enabled,
                "bound_drives_count": bound_drives_count,
            });
        }
        let mut active_channels: Vec<&'static str> = Vec::new();
        let has_emby = cfg.emby_servers.iter().any(|s| s.enabled && !s.base_url.trim().is_empty());
        let has_pansou = pansou_enabled && pansou_configured;
        let has_stremio = cfg.stremio_magnet.addons.iter().any(|a| a.enabled);
        if has_emby {
            active_channels.push("emby");
        }
        if has_pansou {
            active_channels.push("pansou");
        }
        if has_stremio {
            active_channels.push("stremio");
        }

        let emby_fut = async {
            if has_emby {
                tokio::time::timeout(Duration::from_millis(3500), self.search_emby_streams(kw))
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        };
        let pansou_fut = async {
            if !has_pansou {
                let err = if has_bound_drives && !pansou_configured {
                    Some("已绑定网盘，但尚未配置 PanSou 盘搜服务地址".to_string())
                } else if has_bound_drives && !pansou_enabled {
                    Some("已绑定网盘，但 PanSou 盘搜开关未开启".to_string())
                } else {
                    None
                };
                return (Vec::new(), "disabled", err);
            }
            match tokio::time::timeout(Duration::from_millis(10500), self.search_pansou(kw)).await {
                Ok(Ok(hits)) => {
                    let status = if hits.is_empty() { "empty" } else { "ok" };
                    (hits, status, None)
                }
                Ok(Err(e)) => (Vec::new(), "error", Some(e)),
                Err(_) => (
                    Vec::new(),
                    "timeout",
                    Some("PanSou 盘搜响应超时（>10.5s），正在后台继续检索".to_string()),
                ),
            }
        };
        let stremio_fut = async {
            if has_stremio {
                tokio::time::timeout(Duration::from_millis(4200), async {
                    let (m_id, s_id) = tokio::join!(
                        self.resolve_imdb_id_for_title(kw, "movie"),
                        self.resolve_imdb_id_for_title(kw, "series"),
                    );
                    if let Some(imdb) = s_id {
                        self.query_stremio_streams("series", &format!("{imdb}:1:1")).await
                    } else if let Some(imdb) = m_id {
                        self.query_stremio_streams("movie", &imdb).await
                    } else {
                        Vec::new()
                    }
                })
                .await
                .unwrap_or_default()
            } else {
                Vec::new()
            }
        };

        let (emby_items, (pansou_hits, pansou_status, pansou_error), stremio_items) =
            tokio::join!(emby_fut, pansou_fut, stremio_fut);
        json!({
            "pansou_hits": pansou_hits.into_iter().take(12).collect::<Vec<_>>(),
            "emby_items": emby_items.into_iter().take(8).collect::<Vec<_>>(),
            "magnet_hits": stremio_items.into_iter().take(8).collect::<Vec<_>>(),
            "channels_active": active_channels,
            "pansou_status": pansou_status,
            "pansou_error": pansou_error,
            "pansou_configured": pansou_configured,
            "pansou_enabled": pansou_enabled,
            "bound_drives_count": bound_drives_count,
        })
    }

    /// Concurrently queries enabled Emby (C), Stremio (B), and PanSou (A) channels for a title,
    /// returning unified selectable 4K Player streams (including on-demand PanSou & Magnet lines!),
    /// PanSou hits, and magnet candidates.
    pub async fn resolve_premium_for_detail(
        &self,
        title: &str,
        kind: &str,
        imdb_id: Option<&str>,
    ) -> (Vec<WebPlayableStream>, Vec<PanSouHit>, Vec<PremiumStreamItem>) {
        self.resolve_premium_for_detail_with_budget(title, kind, imdb_id, 4200, 2400, 2800)
            .await
    }

    pub async fn resolve_premium_for_detail_with_budget(
        &self,
        title: &str,
        kind: &str,
        imdb_id: Option<&str>,
        pansou_timeout_ms: u64,
        emby_timeout_ms: u64,
        stremio_timeout_ms: u64,
    ) -> (Vec<WebPlayableStream>, Vec<PanSouHit>, Vec<PremiumStreamItem>) {
        self.resolve_premium_for_detail_episode(
            title,
            kind,
            imdb_id,
            None,
            None,
            pansou_timeout_ms,
            emby_timeout_ms,
            stremio_timeout_ms,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn resolve_premium_for_detail_episode(
        &self,
        title: &str,
        kind: &str,
        imdb_id: Option<&str>,
        season: Option<u32>,
        episode: Option<u32>,
        pansou_timeout_ms: u64,
        emby_timeout_ms: u64,
        stremio_timeout_ms: u64,
    ) -> (Vec<WebPlayableStream>, Vec<PanSouHit>, Vec<PremiumStreamItem>) {
        let (cfg,generation)=self.snapshot_with_generation();
        let has_emby = cfg.emby_servers.iter().any(|s| s.enabled && !s.base_url.trim().is_empty());
        let has_stremio = cfg.stremio_magnet.addons.iter().any(|a| a.enabled);
        let has_pansou = cfg.pansou.enabled;
        if !has_emby && !has_stremio && !has_pansou {
            return (Vec::new(), Vec::new(), Vec::new());
        }

        let s_num = season.filter(|&v| v > 0).unwrap_or(1);
        let e_num = episode.filter(|&v| v > 0).unwrap_or(1);
        let ep_key = match kind {
            "series" | "anime" | "variety" => format!("s{s_num}e{e_num}"),
            _ => String::new(),
        };
        let cache_key=format!("{}|{}|{}|{}|{}|{}",generation,kind,imdb_id.unwrap_or(""),ep_key,cfg.priority_policy,title.trim().to_ascii_lowercase());
        if let Ok(cache) = self.detail_premium_cache.read() {
            if let Some((ts, all_completed, playable, pansou_top, magnets_top)) = cache.get(&cache_key) {
                let ttl = if playable.is_empty() && pansou_top.is_empty() && magnets_top.is_empty() {
                    Duration::from_secs(45)
                } else {
                    Duration::from_secs(300)
                };
                // Never serve a partial snapshot (e.g. Stremio-only when PanSou timed out in the 4.2s
                // initial detail call) to a long-budget `/api/detail/hub` enrichment request!
                let acceptable = *all_completed || (pansou_timeout_ms < 8000 && !has_pansou);
                if acceptable && ts.elapsed() < ttl {
                    return (playable.clone(), pansou_top.clone(), magnets_top.clone());
                }
            }
        }

        let emby_fut = async {
            if !has_emby {
                return (Vec::new(), true);
            }
            match tokio::time::timeout(Duration::from_millis(emby_timeout_ms), self.search_emby_streams(title)).await {
                Ok(v) => (v, true),
                Err(_) => (Vec::new(), false),
            }
        };
        let stremio_fut = async {
            if !has_stremio {
                return (Vec::new(), true);
            }
            match tokio::time::timeout(Duration::from_millis(stremio_timeout_ms), async {
                let resolved_imdb = match imdb_id.filter(|s| s.starts_with("tt")) {
                    Some(id) => Some(id.to_string()),
                    None => self.resolve_imdb_id_for_title(title, kind).await,
                };
                if let Some(imdb) = resolved_imdb {
                    let query_id = match kind {
                        "series" | "anime" | "variety" => format!("{imdb}:{s_num}:{e_num}"),
                        _ => imdb,
                    };
                    self.query_stremio_streams(kind, &query_id).await
                } else {
                    Vec::new()
                }
            })
            .await {
                Ok(v) => (v, true),
                Err(_) => (Vec::new(), false),
            }
        };
        let pansou_in_cooldown = self
            .pansou_cooldown_until
            .read()
            .ok()
            .and_then(|g| *g)
            .is_some_and(|until| Instant::now() < until);
        let pansou_fut = async {
            // Long-budget explicit hub fetches bypass short cooldowns so users can always retry immediately.
            let skip_for_cooldown = pansou_in_cooldown && pansou_timeout_ms < 8000;
            if !has_pansou || skip_for_cooldown {
                return (Vec::new(), !has_pansou);
            }
            match tokio::time::timeout(Duration::from_millis(pansou_timeout_ms), self.search_pansou(title)).await {
                Ok(Ok(hits)) => {
                    self.pansou_consecutive_fails
                        .store(0, std::sync::atomic::Ordering::Relaxed);
                    if let Ok(mut cd) = self.pansou_cooldown_until.write() {
                        *cd = None;
                    }
                    (hits, true)
                }
                Ok(Err(_)) => {
                    // Only hard upstream errors increment the circuit breaker; short 25s cooldown after 4 errors.
                    let fails = self
                        .pansou_consecutive_fails
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                        + 1;
                    if fails >= 4 {
                        if let Ok(mut cd) = self.pansou_cooldown_until.write() {
                            *cd = Some(Instant::now() + Duration::from_secs(25));
                        }
                    }
                    (Vec::new(), false)
                }
                Err(_) => {
                    // Soft timeout: do NOT trip global cooldown and do NOT cache empty result!
                    (Vec::new(), false)
                }
            }
        };

        let ((emby_items, emby_done), (stremio_items, stremio_done), (pansou_hits, pansou_done)) =
            tokio::join!(emby_fut, stremio_fut, pansou_fut);
        let all_channels_completed = emby_done && stremio_done && pansou_done;
        if self.config_generation.load(std::sync::atomic::Ordering::Acquire)!=generation{return (Vec::new(),Vec::new(),Vec::new());}

        let mut combined: Vec<PremiumStreamItem> = Vec::new();
        combined.extend(emby_items);
        combined.extend(stremio_items);

        match cfg.priority_policy.as_str() {
            "emby_first" => combined.sort_by(|a, b| {
                let ea = if a.channel == "emby" { 1 } else { 0 };
                let eb = if b.channel == "emby" { 1 } else { 0 };
                eb.cmp(&ea).then_with(|| b.score.cmp(&a.score))
            }),
            _ => combined.sort_by(|a, b| b.score.cmp(&a.score)),
        }

        let mut playable = Vec::new();
        let mut magnets = Vec::new();
        for (idx, it) in combined.into_iter().enumerate() {
            if it.playable_immediately && !it.url.is_empty() {
                let is_hls = it.url.to_ascii_lowercase().contains(".m3u8");
                let source_kind = it.channel.clone();
                let note = match source_kind.as_str() {
                    "emby" => "Emby / Jellyfin 媒体服原画直出 · 零水印".to_string(),
                    "stremio" => "Stremio 4K 插件直链 · 零水印".to_string(),
                    _ => "高画质直连通道 · 零水印".to_string(),
                };
                playable.push(WebPlayableStream {
                    id: format!("hub:{}:{}:{}", source_kind,it.provider.as_deref().unwrap_or("unknown"),idx),
                    label: format!("✦ {}", it.label),
                    quality: it.quality.clone(),
                    url: it.url,
                    format: if is_hls { "hls".into() } else { "mp4".into() },
                    specs: vec![it.quality, "无水印".into()],
                    bitrate_label: "原画直出".into(),
                    source_kind,
                    note,
                });
            } else if it.magnet.is_some() {
                magnets.push(it);
            }
        }

        // Convert top PanSou 4K cloud hits into selectable Player lines (lazy-resolved via /api/hub/pansou/resolve)
        let pansou_top: Vec<PanSouHit> = pansou_hits.into_iter().take(12).collect();
        for (idx, hit) in pansou_top.iter().take(6).enumerate() {
            let prov_cn = provider_cn_name(&hit.provider);
            let ep_badge = extract_episode_span_badge(&hit.title);
            let suffix = if hit.can_direct_play { "" } else { " (待绑定)" };
            let detail_tag = match ep_badge {
                Some(ep) => format!("{} · {}", hit.quality_tag, ep),
                None => hit.quality_tag.clone(),
            };
            let lazy_url = format!(
                "biro-hub://pansou?provider={}&share_url={}&passcode={}&title={}",
                urlencoding_simple(&hit.provider),
                urlencoding_simple(&hit.share_url),
                urlencoding_simple(&hit.passcode),
                urlencoding_simple(&hit.title),
            );
            playable.push(WebPlayableStream {
                id: format!("hub:pansou:{}:{}", hit.provider, idx),
                label: format!("✦ {prov_cn} #{} · {detail_tag}{suffix}", idx + 1),
                quality: format!("{} · 零水印", hit.quality_tag),
                url: lazy_url,
                format: "mp4".into(),
                specs: vec![hit.quality_tag.clone(), format!("{prov_cn}直链"), "无水印".into()],
                bitrate_label: "原盘直链".into(),
                source_kind: "pansou".into(),
                note: if hit.can_direct_play {
                    "点击即刻免囤片临时转存播放，停播自动清理".into()
                } else {
                    format!("请先在「我的 → 网盘 4K 直链」绑定 {prov_cn}")
                },
            });
        }

        // Surface magnet candidates on the detail page too so 4K Stremio magnets never vanish
        // silently; label them clearly when local rqbit isn't enabled/running yet.
        let magnets_top: Vec<PremiumStreamItem> = magnets.into_iter().take(8).collect();
        let has_debrid = !cfg.stremio_magnet.debrid_provider.trim().is_empty()
            && !cfg.stremio_magnet.debrid_api_key.trim().is_empty();
        let rqbit_base = cfg.stremio_magnet.rqbit_url.trim().trim_end_matches('/');
        let rqbit_ready_for_player = has_debrid
            || (cfg.stremio_magnet.rqbit_enabled
                && (!rqbit_base.is_empty()
                    && (!(rqbit_base.contains("127.0.0.1") || rqbit_base.contains("localhost"))
                        || has_local_rqbit_binary()
                        || self
                            .http
                            .get(format!("{rqbit_base}/torrents"))
                            .timeout(Duration::from_millis(450))
                            .send()
                            .await
                            .map(|r| r.status().is_success())
                            .unwrap_or(false))));
        for (idx, m) in magnets_top.iter().take(4).enumerate() {
            if let Some(mag) = &m.magnet {
                let addon_name = m.label.split('·').next().unwrap_or("Stremio").trim();
                let lazy_url = format!("biro-hub://magnet?magnet={}", urlencoding_simple(mag));
                let suffix = if has_debrid {
                    " · Debrid"
                } else if rqbit_ready_for_player {
                    ""
                } else {
                    " (需安装/开启引擎)"
                };
                playable.push(WebPlayableStream {
                    id: format!("hub:magnet:{idx}"),
                    label: format!("✦ 磁力 #{} · {} · {addon_name}{suffix}", idx + 1, m.quality),
                    quality: m.quality.clone(),
                    url: lazy_url,
                    format: "mp4".into(),
                    specs: vec![
                        m.quality.clone(),
                        if has_debrid { "Debrid 极速".into() } else { "磁力流".into() },
                        "无水印".into(),
                    ],
                    bitrate_label: if has_debrid { "云端原盘".into() } else { "P2P 原盘".into() },
                    source_kind: "magnet".into(),
                    note: if has_debrid {
                        "已启用 Debrid 云端极速秒播，全端可用".into()
                    } else if rqbit_ready_for_player {
                        "自动唤醒本机 rqbit 引擎边下边播，停播自动清理".into()
                    } else {
                        "请先在「我的 → 扩展源与磁力」一键安装 rqbit 或配置 Debrid".into()
                    },
                });
            }
        }

        let Ok(_current_config)=self.config.read()else{return (Vec::new(),Vec::new(),Vec::new());};
        if self.config_generation.load(std::sync::atomic::Ordering::Acquire)!=generation{return (Vec::new(),Vec::new(),Vec::new());}
        // Only cache complete snapshots where all enabled channels finished;
        // a fast Stremio response must NEVER poison detail_premium_cache for 300s while PanSou timed out!
        if all_channels_completed {
            if let Ok(mut cache) = self.detail_premium_cache.write() {
                if cache.len() > 160 {
                    cache.clear();
                }
                cache.insert(
                    cache_key,
                    (Instant::now(), true, playable.clone(), pansou_top.clone(), magnets_top.clone()),
                );
            }
        }

        (playable, pansou_top, magnets_top)
    }
}
