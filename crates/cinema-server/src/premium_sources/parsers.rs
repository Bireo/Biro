use super::*;

pub(super) fn parse_stremio_seeders(label: &str) -> Option<u32> {
    // Torrentio / MediaFusion / Comet embed seeder count as `👤 142` or `👤0`
    let idx = label.find('👤')?;
    let rest = &label[idx + '👤'.len_utf8()..];
    let digits: String = rest
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

pub(super) fn has_local_rqbit_binary() -> bool {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(&local_app).join("Biro").join("tools").join("rqbit.exe"));
        candidates.push(PathBuf::from(&local_app).join("Biro").join("tools").join("rqbit"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("rqbit.exe"));
            candidates.push(dir.join("tools").join("rqbit.exe"));
            candidates.push(dir.join("rqbit"));
        }
    }
    candidates.into_iter().any(|p| p.is_file())
}

pub(super) fn is_audio_risk_filename(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.ends_with(".mkv")
        || low.ends_with(".ts")
        || low.contains("ddp")
        || low.contains("eac3")
        || low.contains("ac3")
        || low.contains("dts")
        || low.contains("truehd")
        || low.contains("atmos")
}

pub(super) fn is_dolby_vision_filename(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    if low.contains("dovi")
        || low.contains("dolby.vision")
        || low.contains("dolby vision")
        || low.contains("dolbyvision")
        || low.contains("杜比视界")
    {
        return true;
    }
    low.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok == "dv")
}

pub(super) fn is_hevc_or_10bit_filename(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.contains("hevc")
        || low.contains("h265")
        || low.contains("h.265")
        || low.contains("x265")
        || low.contains("10bit")
        || low.contains("10-bit")
        || low.contains("10 bit")
        || low.contains("main10")
        || low.contains("hi10p")
}

pub(super) fn analyze_media_compat(file_name: &str) -> (bool, bool, bool, bool, bool) {
    let lower_name = file_name.to_ascii_lowercase();
    let is_mkv = lower_name.ends_with(".mkv");
    let is_browser_native_mp4 =
        lower_name.ends_with(".mp4") || lower_name.ends_with(".m4v") || lower_name.ends_with(".webm");
    let is_dolby_vision = is_dolby_vision_filename(file_name);
    let is_hevc_10bit = is_hevc_or_10bit_filename(file_name);
    let is_ddp_or_mkv = is_audio_risk_filename(file_name);
    let direct_browser_compat =
        is_browser_native_mp4 && !is_dolby_vision && !is_hevc_10bit && !is_ddp_or_mkv;
    (
        is_mkv,
        is_dolby_vision,
        is_hevc_10bit,
        is_ddp_or_mkv,
        direct_browser_compat,
    )
}

pub(super) fn pan123_business_error(code: i64, msg: &str) -> String {
    match code {
        5112 => "123 云盘该分享方免登录流量已耗尽，请切换夸克/其他线路或配置 123 云盘 Token".to_string(),
        5103 => format!("123 云盘分享已失效或不存在 (code=5103): {msg}"),
        5104 => format!("123 云盘提取码错误 (code=5104): {msg}"),
        _ => format!("123 云盘返回错误 (code={code}): {msg}"),
    }
}

pub(super) fn is_quark_v2_item_hevc(item: &Value) -> bool {
    for ptr in [
        "/video_info/video_codec",
        "/video_info/codec",
        "/video_info/vcodec",
    ] {
        if let Some(s) = item.pointer(ptr).and_then(|v| v.as_str()) {
            let low = s.to_ascii_lowercase();
            if low.contains("h265")
                || low.contains("hevc")
                || low.contains("hvc1")
                || low.contains("hev1")
                || low.contains("265")
            {
                return true;
            }
        }
    }
    false
}

pub(super) fn select_best_quark_v2_play_stream(
    list: &[Value],
    prefer_m3u8: bool,
) -> Option<(String, String, bool)> {
    select_best_quark_v2_play_stream_detailed(list, prefer_m3u8)
        .map(|(rlbl, u, is_m3u8, _)| (rlbl, u, is_m3u8))
}

pub(super) fn select_best_quark_v2_play_stream_detailed(
    list: &[Value],
    prefer_m3u8: bool,
) -> Option<(String, String, bool, bool)> {
    let rank = |res_name: &str| -> i32 {
        match res_name.to_ascii_lowercase().as_str() {
            "4k" => 60,
            "2k" => 50,
            "super" => 40,
            "high" => 30,
            "low" => 20,
            "normal" => 10,
            _ => 5,
        }
    };
    let mut best: Option<(i32, String, String, bool, bool)> = None;
    for item in list {
        let url = item
            .pointer("/video_info/url")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .trim();
        if url.is_empty() {
            continue;
        }
        let rname = item
            .get("resolution")
            .and_then(|s| s.as_str())
            .unwrap_or("high");
        let fmt = item
            .pointer("/video_info/format")
            .and_then(|s| s.as_str())
            .unwrap_or("");
        let is_m3u8 = url.to_ascii_lowercase().contains(".m3u8")
            || fmt.eq_ignore_ascii_case("hls")
            || fmt.eq_ignore_ascii_case("m3u8");
        let is_hevc = is_quark_v2_item_hevc(item);
        let is_browser_compat = is_m3u8 || !is_hevc;
        let sc = rank(rname)
            + if prefer_m3u8 && is_m3u8 { 1000 } else { 0 }
            + if prefer_m3u8 && !is_hevc { 200 } else { 0 };
        if best.as_ref().map(|(b, _, _, _, _)| sc > *b).unwrap_or(true) {
            best = Some((sc, rname.to_string(), url.to_string(), is_m3u8, is_browser_compat));
        }
    }
    best.map(|(_, rlbl, u, is_m3u8, is_compat)| (rlbl, u, is_m3u8, is_compat))
}

pub(super) fn extract_share_passcode_from_url(share_url: &str) -> Option<String> {
    let parsed = url::Url::parse(share_url.trim()).ok()?;
    for (k, v) in parsed.query_pairs() {
        let kl = k.to_ascii_lowercase();
        if matches!(kl.as_str(), "pwd" | "passcode" | "sharepwd" | "code") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    if let Some(frag) = parsed.fragment() {
        let f = frag.trim();
        for part in f.split('&') {
            if let Some((k, v)) = part.split_once('=') {
                let kl = k.trim().to_ascii_lowercase();
                if matches!(kl.as_str(), "pwd" | "passcode" | "sharepwd" | "code") {
                    let trimmed = v.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
        if (4..=8).contains(&f.len()) && f.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Some(f.to_string());
        }
    }
    None
}

pub(super) fn extract_123pan_candidate_origins(share_url: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(parsed) = url::Url::parse(share_url.trim()) {
        if matches!(parsed.scheme(), "http" | "https") {
            if let Some(host) = parsed.host_str() {
                let host_low = host.to_ascii_lowercase();
                // Bare 123pan domains fail TLS certificate validation (RemoteCertificateNameMismatch).
                let (scheme, normalized_host) = match host_low.as_str() {
                    "123684.com" | "123865.com" | "123912.com" | "123pan.cn" | "123pan.com" => {
                        ("https", format!("www.{host_low}"))
                    }
                    _ => (parsed.scheme(), host_low),
                };
                let origin = match parsed.port() {
                    Some(p) => format!("{scheme}://{normalized_host}:{p}"),
                    None => format!("{scheme}://{normalized_host}"),
                };
                out.push(origin);
            }
        }
    }
    for fallback in [
        "https://www.123684.com",
        "https://www.123865.com",
        "https://www.123912.com",
        "https://www.123pan.cn",
        "https://www.123pan.com",
    ] {
        if !out.iter().any(|existing| existing.eq_ignore_ascii_case(fallback)) {
            out.push(fallback.to_string());
        }
    }
    out
}

pub(super) fn decode_123pan_download_url(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    if let Ok(parsed) = url::Url::parse(trimmed) {
        for (k, v) in parsed.query_pairs() {
            if k.eq_ignore_ascii_case("params") {
                let candidate = v.trim();
                for engine_res in [
                    base64::engine::general_purpose::STANDARD.decode(candidate),
                    base64::engine::general_purpose::STANDARD_NO_PAD.decode(candidate),
                    base64::engine::general_purpose::URL_SAFE.decode(candidate),
                    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(candidate),
                ] {
                    if let Ok(bytes) = engine_res {
                        if let Ok(decoded) = String::from_utf8(bytes) {
                            let d = decoded.trim();
                            if d.starts_with("http://") || d.starts_with("https://") {
                                return d.to_string();
                            }
                        }
                    }
                }
            }
        }
    }
    trimmed.to_string()
}

pub(super) fn extract_cookie_value(set_cookie: &str, name: &str) -> Option<String> {
    let first_pair = set_cookie.split(';').next()?.trim();
    let (k, v) = first_pair.split_once('=')?;
    if k.trim().eq_ignore_ascii_case(name) {
        let val = v.trim();
        if !val.is_empty() {
            return Some(val.to_string());
        }
    }
    None
}

pub(super) fn normalize_baidu_bdclnd(randsk: &str) -> String {
    let s = randsk.trim();
    if s.contains('%') {
        s.to_string()
    } else if s.contains('+') || s.contains('/') || s.contains('=') {
        urlencoding_simple(s)
    } else {
        s.to_string()
    }
}

pub(super) fn upsert_cookie_pair(cookie: &str, name: &str, value: &str) -> String {
    let mut parts: Vec<String> = cookie
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .filter(|p| {
            p.split_once('=')
                .map(|(k, _)| !k.trim().eq_ignore_ascii_case(name))
                .unwrap_or(true)
        })
        .map(ToString::to_string)
        .collect();
    parts.push(format!("{name}={value}"));
    parts.join("; ")
}

pub(super) fn baidu_errno_message(errno: i64, ctx: &str) -> String {
    match errno {
        -21 | -9 | -7 | 105 | 140 => "百度网盘分享已失效或已被取消".to_string(),
        -6 => "百度网盘 Cookie 未登录或已过期，请重新获取完整 Cookie（含 BDUSS 与 STOKEN）".to_string(),
        -12 => "百度网盘分享提取码错误或缺少提取码".to_string(),
        12 | -30 | -32 => "百度网盘目标目录已存在同名文件或网盘空间不足".to_string(),
        2 | 111 => "百度网盘参数或安全令牌校验失败，请重试".to_string(),
        _ => format!("百度网盘{ctx}失败（errno={errno}）"),
    }
}

pub(super) fn extract_magnet_btih(magnet_url: &str) -> Option<String> {
    let trimmed = magnet_url.trim();
    let low = trimmed.to_ascii_lowercase();
    let prefix = "magnet:?xt=urn:btih:";
    if !low.starts_with(prefix) {
        return None;
    }
    let rest = &trimmed[prefix.len()..];
    let hash: String = rest
        .chars()
        .take_while(|c| *c != '&' && !c.is_whitespace())
        .collect();
    if hash.len() >= 16 && hash.chars().all(|c| c.is_ascii_alphanumeric()) {
        Some(hash.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn parse_pansou_node_urls(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split(|c| matches!(c, ',' | ';' | '，' | '；' | '\n' | '\r')) {
        let u = part.trim().trim_end_matches('/').to_string();
        if (u.starts_with("http://") || u.starts_with("https://")) && !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

pub fn guess_episode_number_from_filename(name: &str) -> Option<u32> {
    let low = name.to_ascii_lowercase();
    for tag in ["ep", "e"] {
        let bytes = low.as_bytes();
        let tbytes = tag.as_bytes();
        let mut i = 0;
        while i + tbytes.len() < bytes.len() {
            if &bytes[i..i + tbytes.len()] == tbytes {
                let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphabetic() || (tag == "e" && bytes[i - 1].is_ascii_digit());
                let start = i + tbytes.len();
                let mut end = start;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                if prev_ok && end > start && end - start <= 4 {
                    if let Ok(n) = low[start..end].parse::<u32>() {
                        if n > 0 && n < 5000 {
                            return Some(n);
                        }
                    }
                }
            }
            i += 1;
        }
    }
    if let Some(pos) = name.find('第') {
        let after = &name[pos + '第'.len_utf8()..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            let tail = &after[digits.len()..];
            if tail.starts_with('集') || tail.starts_with('话') || tail.starts_with('期') {
                if let Ok(n) = digits.parse::<u32>() {
                    if n > 0 {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

pub(super) fn is_dir_item(f: &Value) -> bool {
    f.get("dir").and_then(|v| v.as_bool()).unwrap_or(false)
        || f.get("file_type").and_then(|v| v.as_i64()) == Some(0)
}

pub(super) fn is_playable_video_item(f: &Value) -> bool {
    if is_dir_item(f) {
        return false;
    }
    let name = f
        .get("file_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    name.ends_with(".mp4")
        || name.ends_with(".mkv")
        || name.ends_with(".mov")
        || name.ends_with(".ts")
        || name.ends_with(".m4v")
        || name.ends_with(".webm")
}

pub(super) fn episode_patterns_for(ep: u32) -> Vec<String> {
    let ep2 = format!("{ep:02}");
    let ep3 = format!("{ep:03}");
    vec![
        format!("e{ep2}"),
        format!("ep{ep2}"),
        format!("e{ep3}"),
        format!("ep{ep3}"),
        format!("第{ep}集"),
        format!("第{ep2}集"),
        format!("第{ep3}集"),
        format!(" {ep2}."),
        format!("-{ep2}."),
        format!("_{ep2}."),
        format!("[{ep2}]"),
        format!("({ep2})"),
        format!(" {ep3}."),
        format!("-{ep3}."),
        format!("_{ep3}."),
    ]
}

pub(super) fn has_exact_episode_match(videos: &[(String, Value)], ep: u32) -> bool {
    let patterns = episode_patterns_for(ep);
    videos.iter().any(|(_, f)| {
        let low = f
            .get("file_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        patterns.iter().any(|p| low.contains(p))
    })
}

pub(super) fn pick_best_video_for_episode<'a>(
    videos: &'a [(String, Value)],
    episode: Option<u32>,
) -> Option<(&'a str, &'a Value)> {
    if videos.is_empty() {
        return None;
    }
    if let Some(ep) = episode.filter(|&e| e > 0) {
        let patterns = episode_patterns_for(ep);
        if let Some((dir, item)) = videos
            .iter()
            .filter(|(_, f)| {
                let low = f
                    .get("file_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                patterns.iter().any(|p| low.contains(p))
            })
            .max_by_key(|(_, f)| f.get("size").and_then(|v| v.as_u64()).unwrap_or(0))
        {
            return Some((dir.as_str(), item));
        }
    }
    videos
        .iter()
        .max_by_key(|(_, f)| f.get("size").and_then(|v| v.as_u64()).unwrap_or(0))
        .map(|(d, f)| (d.as_str(), f))
}

/// Extracts a clean human-readable media title from noisy PanSou / Stremio / torrent release strings.
pub fn extract_clean_media_title(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    // Strip leading hashtag labels like "#动漫名称：" / "#影视名称：" / "#资源："
    for prefix in [
        "#动漫名称：", "#动漫名称:", "#影视名称：", "#影视名称:", "#片名：", "#片名:",
        "#资源名称：", "#资源名称:", "名称：", "名称:", "片名：", "片名:",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
        }
    }
    // Strip Stremio addon prefixes like "Torrentio · Torrentio 4k DV | HDR · Dune.Part.Two.2024..."
    if s.contains('·') {
        let parts: Vec<&str> = s.split('·').map(|p| p.trim()).filter(|p| !p.is_empty()).collect();
        if parts.len() >= 2 {
            let first_low = parts[0].to_ascii_lowercase();
            if first_low.contains("torrentio")
                || first_low.contains("comet")
                || first_low.contains("mediafusion")
                || first_low.contains("knightcrawler")
                || first_low.contains("stremio")
                || first_low.contains("annatar")
            {
                s = parts.last().copied().unwrap_or(&s).to_string();
            }
        }
    }
    // Cut off PanSou inline description / drive suffixes ("描述：", "简介：", "夸克：", "百度：", "链接：")
    for cut in ["描述：", "描述:", "简介：", "简介:", "剧情：", "夸克：", "夸克:", "百度：", "UC：", "阿里：", "链接：", "http://", "https://"] {
        if let Some(idx) = s.find(cut) {
            if idx >= 1 {
                s = s[..idx].trim().to_string();
            }
        }
    }
    // Strip leading bracketed tags like "【4K】仙逆..."
    loop {
        let t = s.trim();
        let stripped = if let Some(rest) = t.strip_prefix('【') {
            rest.split_once('】').map(|(_, tail)| tail.trim())
        } else if let Some(rest) = t.strip_prefix('[') {
            rest.split_once(']').map(|(_, tail)| tail.trim())
        } else {
            None
        };
        if let Some(next) = stripped {
            if !next.is_empty() {
                s = next.to_string();
                continue;
            }
        }
        break;
    }
    // Strip video container extensions (.mkv/.mp4/.ts/.mov/.avi/.m2ts) before title parsing
    for ext in [".mkv", ".mp4", ".m4v", ".mov", ".avi", ".ts", ".m2ts", ".webm", ".flv", ".strm"] {
        if s.to_ascii_lowercase().ends_with(ext) && s.len() > ext.len() + 2 {
            s.truncate(s.len() - ext.len());
            break;
        }
    }
    // Replace torrent dots/underscores with spaces when no CJK chars are present
    let has_cjk = s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    if !has_cjk && (s.contains('.') || s.contains('_')) {
        let parsed = parse_media_filename(&s);
        if !parsed.clean_title.trim().is_empty() {
            return normalize_search_title(
                parsed
                    .clean_title
                    .trim()
                    .trim_matches(|c| matches!(c, '《' | '》' | '"' | '\'' | '-' | '|')),
            );
        }
        s = s.replace('.', " ").replace('_', " ");
    }
    // Cut at common quality/release/episode tokens
    let lower = s.to_ascii_lowercase();
    let mut cut_at = s.len();
    for tok in [
        " 4k", "4k臻彩", "4k hdr", "4k原盘", " 2160p", " 1080p", " 4320p", " 720p",
        " web-dl", " webdl", " webrip", " bluray", " remux", " hdr", " dv ", " dolby",
        " h265", " x265", " hevc", " h264", " x264", " 10bit", " ddp", " aac",
        " 臻彩", " 更新至", " 更至", " 全集", " 附合集", " [", " 【", " (", "（",
    ] {
        if let Some(idx) = lower.find(tok) {
            if idx >= 2 && idx < cut_at {
                cut_at = idx;
            }
        }
    }
    // Also cut at SxxExx / Sxx markers in mixed CJK/ASCII titles (e.g. "仙逆 S01E170")
    if let Some(m) = regex::Regex::new(r"(?i)[\s._\-]S\d{1,2}(?:E\d{1,4})?(?:[\s._\-]|$)")
        .ok()
        .and_then(|re| re.find(&s))
    {
        if m.start() >= 2 && m.start() < cut_at {
            cut_at = m.start();
        }
    }
    // Also cut at standalone release year like " 2024" / " 2023" for torrent filenames
    if !has_cjk {
        for yr in 1980..=2030 {
            let needle = format!(" {yr}");
            if let Some(idx) = lower.find(&needle) {
                if idx >= 2 && idx < cut_at {
                    cut_at = idx;
                }
            }
        }
    }
    s.truncate(cut_at);
    normalize_search_title(s.trim().trim_matches(|c| matches!(c, '《' | '》' | '"' | '\'' | '-' | '|')))
}

pub fn infer_source_label(source_kind: &str, provider: &str, id: &str, url: &str) -> String {
    let p = provider.trim().to_ascii_lowercase();
    let sk = source_kind.trim().to_ascii_lowercase();
    let idl = id.trim().to_ascii_lowercase();
    let ul = url.trim().to_ascii_lowercase();
    if p == "quark" || idl.contains("quark") || ul.contains("quark.cn") {
        "夸克".into()
    } else if p == "uc" || idl.contains("pansou:uc") || idl.contains("drive.uc.cn") || ul.contains("drive.uc.cn") {
        "UC".into()
    } else if p == "115" || idl.contains("115.com") || idl.contains("115cdn") || ul.contains("115.com") || ul.contains("115cdn") {
        "115".into()
    } else if p == "aliyun" || p == "alipan" || idl.contains("alipan") || idl.contains("aliyundrive") || ul.contains("alipan") || ul.contains("aliyundrive") {
        "阿里云盘".into()
    } else if p == "baidu" || idl.contains("pan.baidu.com") || ul.contains("pan.baidu.com") {
        "百度".into()
    } else if p == "123" || idl.contains("123pan") || idl.contains("123684") || ul.contains("123pan") || ul.contains("123684") {
        "123云盘".into()
    } else if p == "openlist" || sk == "alist" || sk == "webdav" {
        "WebDAV".into()
    } else if sk == "emby" || idl.starts_with("emby:") {
        "Emby".into()
    } else if sk == "jellyfin" || idl.starts_with("jellyfin:") {
        "Jellyfin".into()
    } else if sk == "magnet" || sk == "stremio" || idl.starts_with("magnet:") || ul.starts_with("magnet:") {
        "磁力".into()
    } else if sk == "pansou" || idl.starts_with("pansou:") || idl.starts_with("hub:") {
        "网盘".into()
    } else if sk == "local" || sk == "smb" || idl.starts_with("local:") || idl.starts_with("smb:") {
        "本地".into()
    } else {
        "在线".into()
    }
}

pub fn extract_preserved_spec_badges(
    combined_raw: &str,
    specs: &core_domain::MediaSpecs,
    source_label: &str,
) -> (String, Vec<String>) {
    let upper = combined_raw.to_ascii_uppercase();
    let res = if specs.resolution.as_deref() == Some("2160p")
        || upper.contains("2160P")
        || upper.contains("4K")
        || upper.contains("UHD")
    {
        "4K"
    } else if specs.resolution.as_deref() == Some("1080p") || upper.contains("1080P") {
        "1080P"
    } else if specs.resolution.as_deref() == Some("720p") || upper.contains("720P") {
        "720P"
    } else {
        ""
    };

    let has_dv = specs.dynamic_range.contains(&DynamicRange::DolbyVision)
        || upper.contains("DOVI")
        || upper.contains("DOLBY VISION")
        || upper.contains(".DV.")
        || upper.contains(" DV ");
    let has_hdr = specs.dynamic_range.contains(&DynamicRange::Hdr10Plus)
        || specs.dynamic_range.contains(&DynamicRange::Hdr10)
        || upper.contains("HDR");
    let has_10bit = upper.contains("10BIT") || upper.contains("MA10P") || upper.contains("HI10P");
    let has_remux = upper.contains("REMUX") || combined_raw.contains("原盘");

    let quality_tag: String = match (res, has_dv, has_hdr, has_remux) {
        ("4K", true, _, _) => "4K DV".into(),
        ("4K", false, true, _) => "4K HDR".into(),
        ("4K", false, false, true) => "4K 原盘".into(),
        ("4K", false, false, false) => "4K".into(),
        ("1080P", false, true, _) => "1080P HDR".into(),
        ("1080P", _, _, true) => "1080P 原盘".into(),
        (r, _, _, _) if !r.is_empty() => r.into(),
        _ => "高清".into(),
    };

    let mut badges: Vec<String> = Vec::new();
    if !source_label.is_empty() {
        badges.push(source_label.to_string());
    }
    if !quality_tag.is_empty() && quality_tag != "高清" {
        badges.push(quality_tag.clone());
    }
    if has_10bit && badges.len() < 3 {
        badges.push("10bit".into());
    } else if let Some(codec) = specs.video_codec.as_deref() {
        if (codec == "HEVC" || codec == "AV1") && badges.len() < 3 {
            badges.push(if codec == "HEVC" { "H265".into() } else { codec.into() });
        }
    }
    (quality_tag, badges)
}

/// Extracts clean episode coverage badges such as "更新至172集", "全172集", or "S01E01-E172".
pub fn extract_episode_span_badge(raw: &str) -> Option<String> {
    let chars: Vec<char> = raw.chars().collect();
    let s = raw;
    for prefix in ["更新至", "更至", "更新", "全"] {
        if let Some(pos) = s.find(prefix) {
            let after = &s[pos + prefix.len()..];
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                let tail = &after[digits.len()..];
                if tail.starts_with('集') || tail.starts_with('话') || tail.starts_with('期') {
                    let unit = tail.chars().next().unwrap_or('集');
                    let head = if prefix == "全" { "全" } else { "更新至" };
                    return Some(format!("{head}{digits}{unit}"));
                }
            }
        }
    }
    let low = s.to_ascii_lowercase();
    if let Some(pos) = low.find("s01e") {
        let slice: String = s[pos..].chars().take(15).collect();
        let trimmed = slice.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
        if trimmed.len() >= 6 && chars.len() >= 6 {
            return Some(trimmed.to_string());
        }
    }
    None
}

pub fn normalize_search_title(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for sep in ['（', '(', '[', '【', '：', ':'] {
        if let Some(idx) = s.find(sep) {
            if idx >= 2 {
                s = s[..idx].trim().to_string();
            }
        }
    }
    let suffixes = [
        "普通话版", "国语版", "粤语版", "英语版", "日语版", "韩语版",
        "中字版", "中文字幕", "双语版", "国粤双语", "修复版", "导演剪辑版",
        "加长版", "未删减版", "完整版", "高清版", "蓝光版", "4K版", "4k版",
        "第一季", "第二季", "第三季", "第四季", "第五季",
        "第1季", "第2季", "第3季", "第4季", "第5季",
        "HD", "BD", "1080P", "4K", "国语", "粤语", "普通话",
    ];
    loop {
        let mut changed = false;
        for suffix in suffixes {
            if let Some(stripped) = s.strip_suffix(suffix) {
                let t = stripped.trim();
                if !t.is_empty() {
                    s = t.to_string();
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    s.trim().to_string()
}

// ======================== Pure Parsers & Quality Classifiers (100% Unit-Tested) ========================

pub fn classify_quality_tag(text: &str) -> (&'static str, i32) {
    let low = text.to_ascii_lowercase();
    if low.contains("remux") && (low.contains("4k") || low.contains("2160")) {
        ("4K Remux", 100)
    } else if low.contains("杜比视界") || low.contains("dolby") || low.contains("dv") {
        ("4K 杜比视界", 95)
    } else if low.contains("4k") || low.contains("2160p") || low.contains("uhd") {
        ("4K HDR", 90)
    } else if low.contains("hdr") || low.contains("高码") || low.contains("原盘") {
        ("高码原画", 80)
    } else if low.contains("1080") || low.contains("bd") || low.contains("蓝光") {
        ("1080P 原画", 65)
    } else {
        ("高清无水印", 45)
    }
}

pub fn extract_quark_uc_pwd_id(share_url: &str) -> Option<String> {
    extract_share_segment(share_url).filter(|id| id.len() >= 8)
}

pub fn extract_share_segment(share_url: &str) -> Option<String> {
    let idx = share_url.find("/s/")?;
    let rest = &share_url[idx + 3..];
    let id: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if id.is_empty() { None } else { Some(id) }
}

pub fn provider_cn_name(prov: &str) -> &'static str {
    match prov {
        "quark" => "夸克网盘",
        "uc" => "UC 网盘",
        "baidu" => "百度网盘",
        "aliyun" => "阿里云盘",
        "115" => "115 网盘",
        "123" => "123 云盘",
        "tianyi" => "天翼云盘",
        "xunlei" => "迅雷云盘",
        "mobile" => "移动云盘",
        "pikpak" => "PikPak",
        "openlist" => "OpenList",
        _ => "云盘",
    }
}

pub fn is_provider_direct_ready(provider: &str, enabled_drives: &HashSet<String>) -> bool {
    if provider == "123" {
        return true;
    }
    enabled_drives.contains(provider)
        && matches!(provider, "quark" | "uc" | "aliyun" | "baidu" | "openlist")
}

pub fn clean_pansou_title(raw: &str) -> String {
    let mut s = raw.trim().replace('\n', " ").replace('\r', " ");
    for prefix in ["资源标题：", "资源标题:", "名称：", "名称:", "片名：", "片名:"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
        }
    }
    for cut in ["资源描述：", "资源描述:", "描述：", "描述:", "简介：", "简介:", "剧情：", "剧情:", "夸克：", "夸克:", "链接：", "链接:"] {
        if let Some(idx) = s.find(cut) {
            if idx >= 4 {
                s = s[..idx].trim().to_string();
            }
        }
    }
    let trimmed = s.trim_end_matches(|c: char| matches!(c, '.' | '。' | ' ' | '-' | '·' | ',' | '，'));
    let out: String = trimmed.chars().take(54).collect();
    if out.is_empty() {
        raw.trim().chars().take(54).collect()
    } else {
        out
    }
}

pub fn normalize_pansou_provider(raw: &str, url: &str) -> String {
    let p = raw.trim().to_ascii_lowercase();
    let mapped = match p.as_str() {
        "quark" | "quarkpan" | "夸克" | "夸克网盘" => "quark",
        "uc" | "ucpan" | "uc网盘" => "uc",
        "baidu" | "baidupan" | "bd" | "百度" | "百度网盘" => "baidu",
        "aliyun" | "alipan" | "ali" | "阿里" | "阿里云盘" => "aliyun",
        "123" | "123pan" | "123云盘" => "123",
        "115" | "115pan" | "115网盘" => "115",
        "tianyi" | "189" | "cloud189" | "天翼" | "天翼云盘" => "tianyi",
        "xunlei" | "xl" | "迅雷" | "迅雷云盘" => "xunlei",
        "mobile" | "139" | "cmcc" | "移动" | "移动云盘" => "mobile",
        "pikpak" => "pikpak",
        "openlist" | "alist" => "openlist",
        _ => "",
    };
    if !mapped.is_empty() {
        return mapped.to_string();
    }
    let u = url.to_ascii_lowercase();
    if u.contains("pan.quark.cn") {
        "quark".into()
    } else if u.contains("drive.uc.cn") {
        "uc".into()
    } else if u.contains("pan.baidu.com") {
        "baidu".into()
    } else if u.contains("alipan.com") || u.contains("aliyundrive.com") {
        "aliyun".into()
    } else if u.contains("123pan.com") || u.contains("123pan.cn") || u.contains("123684.com") || u.contains("123865.com") || u.contains("123912.com") {
        "123".into()
    } else if u.contains("115.com") || u.contains("115cdn.com") || u.contains("anxia.com") {
        "115".into()
    } else if u.contains("cloud.189.cn") {
        "tianyi".into()
    } else if u.contains("pan.xunlei.com") {
        "xunlei".into()
    } else if u.contains("caiyun.139.com") {
        "mobile".into()
    } else if u.contains("mypikpak.com") {
        "pikpak".into()
    } else if !p.is_empty() {
        p
    } else {
        "quark".into()
    }
}

pub fn cloud_drive_redirect_domains(provider: &str) -> Vec<String> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "quark" => vec!["quark.cn".into()],
        "uc" => vec!["uc.cn".into(), "quark.cn".into()],
        "baidu" => vec!["baidu.com".into(), "baidupcs.com".into()],
        "aliyun" => vec!["alipan.com".into(), "aliyundrive.net".into(), "aliyundrive.com".into(), "aliyuncs.com".into()],
        "123" => vec!["123pan.com".into(), "123pan.cn".into(), "123684.com".into(), "123865.com".into(), "123912.com".into()],
        _ => Vec::new(),
    }
}

pub fn parse_pansou_response(body: &Value, enabled_drives: &HashSet<String>) -> Vec<PanSouHit> {
    let mut hits = Vec::new();
    let mut seen_urls = HashSet::new();

    let mut push_item = |raw_prov: &str, item: &Value, fallback_note: &str| {
        let url = item
            .get("url")
            .or_else(|| item.get("link"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if url.is_empty() || !seen_urls.insert(url.to_string()) {
            return;
        }
        let provider = normalize_pansou_provider(raw_prov, url);
        let note = item
            .get("note")
            .or_else(|| item.get("title"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_note);
        let clean_title = clean_pansou_title(note);
        let passcode = item
            .get("password")
            .or_else(|| item.get("pwd"))
            .or_else(|| item.get("code"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let (q_tag, q_score) = classify_quality_tag(note);
        let direct = is_provider_direct_ready(&provider, enabled_drives);
        hits.push(PanSouHit {
            provider: provider.clone(),
            title: clean_title,
            share_url: url.to_string(),
            passcode: passcode.to_string(),
            quality_tag: q_tag.to_string(),
            quality_score: q_score + if direct { 30 } else { 0 },
            source_note: item
                .get("source")
                .or_else(|| item.get("channel"))
                .and_then(|v| v.as_str())
                .unwrap_or("PanSou")
                .to_string(),
            can_direct_play: direct,
            verified_alive: provider == "openlist",
        });
    };

    // Format 1: Standard PanSou `{ "data": { "merged_by_type": { "quark": [...], ... } } }` or root `merged_by_type`
    let mut found_any = false;
    if let Some(map) = body
        .pointer("/data/merged_by_type")
        .or_else(|| body.get("merged_by_type"))
        .and_then(|v| v.as_object())
    {
        for (prov, arr_val) in map {
            let Some(arr) = arr_val.as_array() else {
                continue;
            };
            for item in arr {
                push_item(prov, item, "4K 公开分享");
                found_any = true;
            }
        }
    }

    // Format 2: Raw PanSou `{ "data": { "results": [ { "title": ..., "links": [ { "type": "quark", "url": ..., "password": ... } ] } ] } }`
    // or flat item list under `/data/results` or `/results`
    if !found_any {
        if let Some(arr) = body
            .pointer("/data/results")
            .or_else(|| body.get("results"))
            .and_then(|v| v.as_array())
        {
            for entry in arr {
                let entry_title = entry
                    .get("title")
                    .or_else(|| entry.get("note"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("4K 公开分享")
                    .trim();
                if let Some(links) = entry.get("links").and_then(|v| v.as_array()) {
                    for link in links {
                        let raw_prov = link
                            .get("type")
                            .or_else(|| link.get("cloud_type"))
                            .or_else(|| link.get("provider"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        push_item(raw_prov, link, entry_title);
                    }
                } else {
                    let raw_prov = entry
                        .get("type")
                        .or_else(|| entry.get("cloud_type"))
                        .or_else(|| entry.get("provider"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    push_item(raw_prov, entry, entry_title);
                }
            }
        }
    }

    hits.sort_by(|a, b| b.quality_score.cmp(&a.quality_score));
    hits
}

/// Parses MoonTV / LibreTV / TVBox / `ciweihaha/tv-resources` JSON subscriptions into Biro `VodSourceConfig`s.
pub fn parse_vod_subscription_json(raw_json: &str) -> Result<Vec<VodSourceConfig>, String> {
    let val: Value =
        serde_json::from_str(raw_json).map_err(|e| format!("订阅 JSON 格式无效: {e}"))?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    let mut push_site = |key_opt: Option<&str>, name: &str, api: &str| {
        let clean_api = api.trim();
        if (!clean_api.starts_with("http://") && !clean_api.starts_with("https://"))
            || !seen.insert(clean_api.to_ascii_lowercase())
        {
            return;
        }
        let clean_name = name.trim();
        let label = if clean_name.is_empty() {
            "订阅影视源"
        } else {
            clean_name
        };
        let id = match key_opt.filter(|k| !k.trim().is_empty()) {
            Some(k) => format!("vod:sub:{}", k.trim()),
            None => format!("vod:sub:{}", out.len() + 1),
        };
        out.push(VodSourceConfig {
            id,
            name: label.to_string(),
            api_url: clean_api.to_string(),
            enabled: true,
            ad_free: false,
            priority: 18,
            last_latency_ms: None,
            status: "订阅导入 · 待测速".to_string(),
        });
    };

    // Format 1: MoonTV / LibreTV `{ "api_site": { "key": { "name": "...", "api": "..." } } }`
    if let Some(obj) = val.get("api_site").and_then(|v| v.as_object()) {
        for (k, entry) in obj {
            let name = entry.get("name").and_then(|v| v.as_str()).unwrap_or(k);
            let api = entry
                .get("api")
                .or_else(|| entry.get("url"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            push_site(Some(k), name, api);
        }
    }

    // Format 2: TVBox / LunaTV `{ "sites": [ { "key":..., "name":..., "api":... } ] }`
    for arr_key in ["sites", "sources", "vod_sources"] {
        if let Some(arr) = val.get(arr_key).and_then(|v| v.as_array()) {
            for item in arr {
                let k = item.get("key").or_else(|| item.get("id")).and_then(|v| v.as_str());
                let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let api = item
                    .get("api")
                    .or_else(|| item.get("api_url"))
                    .or_else(|| item.get("url"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                push_site(k, name, api);
            }
        }
    }

    // Format 3: Direct JSON array `[ { "name":..., "api":... } ]`
    if let Some(arr) = val.as_array() {
        for item in arr {
            let k = item.get("key").or_else(|| item.get("id")).and_then(|v| v.as_str());
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let api = item
                .get("api")
                .or_else(|| item.get("api_url"))
                .or_else(|| item.get("url"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            push_site(k, name, api);
        }
    }

    if out.is_empty() {
        return Err("未在订阅 JSON 中解析到有效的 HTTP/HTTPS MacCMS 采集接口".to_string());
    }
    Ok(out)
}

/// Curated one-click GitHub open-source 4K Stremio addon presets.
pub fn curated_stremio_presets() -> Vec<Value> {
    vec![
        json!({
            "id": "preset.torrentio.4k",
            "name": "Torrentio 4K",
            "manifest_url": "https://torrentio.strem.fun/manifest.json",
            "tag": "推荐 · 本地 rqbit 免配置",
            "description": "经典高码率 4K Remux / 杜比视界资源聚合（配合本地 rqbit 或 Debrid 即可直接边下边播）",
        }),
        json!({
            "id": "preset.mediafusion.4k",
            "name": "MediaFusion 4K",
            "manifest_url": "https://mediafusion.elfhosted.com/manifest.json",
            "tag": "4K HDR · 需自配 Debrid",
            "description": "开源 Stremio 4K 聚合插件（ElfHosted 公网需粘贴个人 Debrid 配置后的 manifest 链接）",
        }),
        json!({
            "id": "preset.comet.4k",
            "name": "Comet 4K",
            "manifest_url": "https://comet.elfhosted.com/manifest.json",
            "tag": "4K 索引 · 需自配 Debrid",
            "description": "高速 Stremio 4K 资源索引器（ElfHosted 公网需粘贴个人 Debrid 配置后的 manifest 链接）",
        }),
    ]
}

/// Wraps an external HTTP/HTTPS Stremio stream URL via a configured MediaFlow Proxy instance.
pub fn wrap_mediaflow_stream_url(raw_url: &str, proxy_base: &str, api_password: &str) -> String {
    let base = proxy_base.trim().trim_end_matches('/');
    if base.is_empty()
        || (!base.starts_with("http://") && !base.starts_with("https://"))
        || (!raw_url.starts_with("http://") && !raw_url.starts_with("https://"))
    {
        return raw_url.to_string();
    }
    if raw_url.starts_with(base) && raw_url.contains("/proxy/stream") {
        return raw_url.to_string();
    }
    let mut out = format!("{base}/proxy/stream?d={}", urlencoding_simple(raw_url));
    let pw = api_password.trim();
    if !pw.is_empty() {
        out.push_str("&api_password=");
        out.push_str(&urlencoding_simple(pw));
    }
    out
}

pub(super) fn is_quark_uc_dead_code(code: i64) -> bool {
    matches!(code, 41004 | 41006 | 41008 | 41010 | 41011)
}

pub(super) fn is_quark_uc_transient_or_auth(code: i64, msg: &str) -> bool {
    let msg_lower = msg.to_ascii_lowercase();
    matches!(code, 401 | 403 | 429 | 31001)
        || msg.contains("登录")
        || msg.contains("频繁")
        || msg.contains("限流")
        || msg.contains("验证")
        || msg.contains("繁忙")
        || msg.contains("超时")
        || msg_lower.contains("login")
        || msg_lower.contains("rate")
        || msg_lower.contains("busy")
}

pub(super) fn classify_quark_uc_token_response(http_status: u16, body: &Value) -> Result<String, ShareProbeStatus> {
    if http_status == 429 || http_status >= 500 {
        return Err(ShareProbeStatus::Unknown);
    }
    let code = body.get("code").and_then(|c| c.as_i64());
    let msg = body
        .get("message")
        .or_else(|| body.get("msg"))
        .and_then(|s| s.as_str())
        .unwrap_or("");
    let stoken = body
        .pointer("/data/stoken")
        .and_then(|s| s.as_str())
        .filter(|s| !s.is_empty());

    match code {
        Some(0) => match stoken {
            Some(tok) => Ok(tok.to_string()),
            None if http_status == 200 => Err(ShareProbeStatus::ConfirmedDead),
            None => Err(ShareProbeStatus::Unknown),
        },
        Some(c) => {
            if is_quark_uc_transient_or_auth(c, msg) {
                return Err(ShareProbeStatus::Unknown);
            }
            if is_quark_uc_dead_code(c)
                || msg.contains("失效")
                || msg.contains("不存在")
                || msg.contains("已删除")
                || msg.contains("已取消")
                || msg.contains("违规")
            {
                return Err(ShareProbeStatus::ConfirmedDead);
            }
            if http_status == 200 && stoken.is_none() {
                Err(ShareProbeStatus::ConfirmedDead)
            } else {
                Err(ShareProbeStatus::Unknown)
            }
        }
        None => Err(ShareProbeStatus::Unknown),
    }
}

pub(super) fn apply_probe_outcomes(
    probed: Vec<(PanSouHit, ShareProbeStatus)>,
    others: Vec<PanSouHit>,
) -> (Vec<PanSouHit>, usize) {
    let mut kept = Vec::new();
    let mut filtered_dead_count = 0usize;
    for (mut hit, status) in probed {
        match status {
            ShareProbeStatus::Alive => {
                hit.verified_alive = true;
                kept.push(hit);
            }
            ShareProbeStatus::Unknown => {
                hit.verified_alive = false;
                kept.push(hit);
            }
            ShareProbeStatus::ConfirmedDead => {
                filtered_dead_count += 1;
            }
        }
    }
    kept.extend(others.into_iter().take(12));
    kept.sort_by(|a, b| {
        b.verified_alive
            .cmp(&a.verified_alive)
            .then_with(|| b.can_direct_play.cmp(&a.can_direct_play))
            .then_with(|| b.quality_score.cmp(&a.quality_score))
    });
    (kept, filtered_dead_count)
}

/// Extracts Quark / UC / Baidu / 123pan / Aliyun / 115 / Tianyi / Xunlei share links and passcodes
/// from public Telegram web preview HTML (`https://t.me/s/<channel>?q=<kw>`).
pub(super) fn parse_tg_channel_html_to_pansou_hits(
    html: &str,
    channel: &str,
    enabled_drives: &HashSet<String>,
) -> Vec<PanSouHit> {
    const SHARE_HOSTS: &[(&str, &str)] = &[
        ("pan.quark.cn/s/", "quark"),
        ("drive.uc.cn/s/", "uc"),
        ("pan.baidu.com/s/", "baidu"),
        ("www.123pan.com/s/", "123"),
        ("123pan.com/s/", "123"),
        ("www.123684.com/s/", "123"),
        ("www.123865.com/s/", "123"),
        ("www.123912.com/s/", "123"),
        ("www.alipan.com/s/", "aliyun"),
        ("www.aliyundrive.com/s/", "aliyun"),
        ("115.com/s/", "115"),
        ("115cdn.com/s/", "115"),
        ("cloud.189.cn/", "tianyi"),
        ("pan.xunlei.com/s/", "xunlei"),
    ];
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    for segment in html.split("tgme_widget_message_text").skip(1) {
        let block_end = segment.find("</div>").unwrap_or(segment.len()).min(8192);
        let raw_block = &segment[..block_end];
        let mut plain = String::with_capacity(raw_block.len().min(2048));
        let mut in_tag = false;
        let mut i = 0;
        let bytes = raw_block.as_bytes();
        while i < bytes.len() {
            if bytes[i] == b'<' {
                if raw_block[i..].starts_with("<br") {
                    plain.push('\n');
                }
                in_tag = true;
            } else if bytes[i] == b'>' {
                in_tag = false;
            } else if !in_tag {
                if let Some(ch) = raw_block[i..].chars().next() {
                    plain.push(ch);
                    i += ch.len_utf8();
                    continue;
                }
            }
            i += 1;
        }
        let plain = plain
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">");
        let title_line = plain
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with("http") && !l.starts_with('#'))
            .unwrap_or("4K 网盘分享");
        let clean_title = clean_pansou_title(title_line);
        let (q_tag, q_score) = classify_quality_tag(&plain);
        let fallback_pwd = extract_passcode_from_text(&plain).unwrap_or_default();

        // Scan raw_block for both href="..." and plain-text https://... share URLs
        let mut scan_pos = 0;
        while let Some(rel) = raw_block[scan_pos..].find("http") {
            let start = scan_pos + rel;
            let rest = &raw_block[start..];
            if !(rest.starts_with("https://") || rest.starts_with("http://")) {
                scan_pos = start + 4;
                continue;
            }
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | '）' | '】'))
                .unwrap_or(rest.len());
            let candidate = rest[..end].replace("&amp;", "&");
            scan_pos = start + end.max(4);
            let lower = candidate.to_ascii_lowercase();
            let Some((_, prov)) = SHARE_HOSTS.iter().find(|(pat, _)| lower.contains(pat)) else {
                continue;
            };
            if !seen.insert(candidate.clone()) {
                continue;
            }
            let pwd = extract_share_passcode_from_url(&candidate).unwrap_or_else(|| fallback_pwd.clone());
            let direct = is_provider_direct_ready(prov, enabled_drives);
            hits.push(PanSouHit {
                provider: (*prov).to_string(),
                title: clean_title.clone(),
                share_url: candidate,
                passcode: pwd,
                quality_tag: q_tag.to_string(),
                quality_score: q_score + if direct { 30 } else { 0 },
                source_note: format!("内置频道 @{channel}"),
                can_direct_play: direct,
                verified_alive: false,
            });
        }
    }
    hits
}

fn extract_passcode_from_text(text: &str) -> Option<String> {
    for marker in ["提取码", "密码", "访问码", "pwd=", "code="] {
        if let Some(idx) = text.find(marker) {
            let tail = &text[idx + marker.len()..];
            let trimmed = tail.trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, ':' | '：' | '=' | '【' | '[' | '(')
            });
            let token: String = trimmed
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .take(8)
                .collect();
            if token.len() == 4 || token.len() == 6 {
                return Some(token);
            }
        }
    }
    None
}

pub(super) fn urlencoding_simple(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

