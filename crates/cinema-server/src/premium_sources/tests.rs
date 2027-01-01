use super::*;


    #[test]
    fn parses_moontv_tvbox_and_array_subscriptions() {
        let moontv = r#"{"api_site":{"dy":{"name":"电影4K","api":"https://example.com/api.php/provide/vod"}}}"#;
        let res1 = parse_vod_subscription_json(moontv).unwrap();
        assert_eq!(res1.len(), 1);
        assert_eq!(res1[0].name, "电影4K");

        let tvbox = r#"{"sites":[{"key":"s1","name":"极速源","api":"https://a.example.com/vod"},{"key":"s2","name":"无效","api":"csp_XBPQ"}]}"#;
        let res2 = parse_vod_subscription_json(tvbox).unwrap();
        assert_eq!(res2.len(), 1);
        assert_eq!(res2[0].id, "vod:sub:s1");
    }

    #[test]
    fn parses_pansou_hits_and_ranks_4k_direct_first() {
        let sample = json!({
            "data": {
                "merged_by_type": {
                    "quark": [
                        {"url": "https://pan.quark.cn/s/abc123456789", "note": "沙丘2 2160p 4K Remux 杜比视界", "password": "8888", "source": "tg:4k"},
                        {"url": "https://pan.quark.cn/s/def123456789", "note": "沙丘2 1080p", "password": "", "source": "tg:hd"}
                    ],
                    "115": [
                        {"url": "https://115.com/s/sw123456789", "note": "沙丘2 4K HDR", "password": ""}
                    ]
                }
            }
        });
        let enabled: HashSet<String> = ["quark".to_string()].into_iter().collect();
        let hits = parse_pansou_response(&sample, &enabled);
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].provider, "quark");
        assert!(hits[0].can_direct_play);
        assert_eq!(hits[0].quality_tag, "4K Remux");
        assert_eq!(
            extract_quark_uc_pwd_id("https://pan.quark.cn/s/abc123456789?entry=fun").as_deref(),
            Some("abc123456789")
        );
    }

    #[test]
    fn hub_config_persists_and_masks_secrets() {
        let tmp_dir = std::env::temp_dir().join(format!("biro_hub_test_{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.save_pansou_settings(true, "http://127.0.0.1:8888/".into(), true, None)
            .unwrap();
        mgr.upsert_cloud_drive(CloudDriveAccount {
            id: "drive:quark:1".into(),
            provider: "quark".into(),
            label: "我的空夸克".into(),
            enabled: true,
            credential: "secret_cookie_value_12345678".into(),
            endpoint_url: String::new(),
            status: "已授权".into(),
            last_checked_ms: None,
        })
        .unwrap();
        let summary = mgr.ui_summary_json();
        assert_eq!(summary["pansou"]["api_url"], "http://127.0.0.1:8888");
        assert_eq!(summary["pansou"]["drives"][0]["has_credential"], true);
        assert!(!summary["pansou"]["drives"][0]["credential_masked"]
            .as_str()
            .unwrap()
            .contains("cookie_value"));
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn extracts_clean_titles_and_episode_spans_from_noisy_hub_entries() {
        assert_eq!(
            extract_clean_media_title("仙逆 4K臻彩MAX [附合集篇+剧场版][更新至172集]描述：乡村平凡少年王林"),
            "仙逆"
        );
        assert_eq!(
            extract_clean_media_title("Torrentio · Torrentio 4k DV | HDR · Dune.Part.Two.2024.2160p.WEB-DL.H265"),
            "Dune Part Two"
        );
        assert_eq!(
            extract_clean_media_title("Renegade.Immortal.S01E170.2023.2160p.WEB-DL.H265.10bit.DDP2.0-PanWEB.mkv"),
            "Renegade Immortal"
        );
        assert_eq!(
            extract_episode_span_badge("仙逆 4K臻彩MAX [更新至172集]").as_deref(),
            Some("更新至172集")
        );
        assert_eq!(
            parse_pansou_node_urls("https://my.node.com/ , https://so.252035.xyz;\nhttps://my.node.com"),
            vec!["https://my.node.com".to_string(), "https://so.252035.xyz".to_string()]
        );
        assert_eq!(
            guess_episode_number_from_filename("Renegade.Immortal.S01E170.2023.2160p.mkv"),
            Some(170)
        );
        assert_eq!(guess_episode_number_from_filename("仙逆 第08集 4K.mp4"), Some(8));
        let parsed = parse_media_filename("Renegade.Immortal.S01E170.2023.2160p.WEB-DL.H265.10bit.DDP2.0-PanWEB.mkv");
        assert_eq!(parsed.clean_title, "Renegade Immortal");
        assert_eq!(parsed.season, Some(1));
        assert_eq!(parsed.episode, Some(170));
        assert_eq!(parsed.year, Some(2023));
        let (qt, badges) = extract_preserved_spec_badges(
            "Renegade.Immortal.S01E170.2023.2160p.WEB-DL.H265.10bit.DDP2.0-PanWEB.mkv",
            &parsed.specs,
            "夸克",
        );
        assert_eq!(qt, "4K");
        assert_eq!(badges, vec!["夸克", "4K", "10bit"]);
    }

    #[test]
    fn stremio_presets_and_mediaflow_proxy_wrapping_work() {
        let presets = curated_stremio_presets();
        assert_eq!(presets.len(), 3);
        assert_eq!(presets[0]["name"], "Torrentio 4K");
        assert_eq!(
            presets[0]["manifest_url"],
            "https://torrentio.strem.fun/manifest.json"
        );
        assert_eq!(presets[1]["name"], "MediaFusion 4K");
        assert_eq!(
            presets[1]["manifest_url"],
            "https://mediafusion.elfhosted.com/manifest.json"
        );
        assert_eq!(presets[2]["name"], "Comet 4K");
        assert_eq!(
            presets[2]["manifest_url"],
            "https://comet.elfhosted.com/manifest.json"
        );

        let raw = "https://cdn.example.com/4k/movie.mkv?token=a&b=1";
        assert_eq!(wrap_mediaflow_stream_url(raw, "", ""), raw);
        let wrapped = wrap_mediaflow_stream_url(raw, "https://mf.myhost.dev/", "s3cr3t!");
        assert!(wrapped.starts_with("https://mf.myhost.dev/proxy/stream?d=https%3A%2F%2Fcdn.example.com"));
        assert!(wrapped.ends_with("&api_password=s3cr3t%21"));
        // Avoid double-wrapping
        assert_eq!(
            wrap_mediaflow_stream_url(&wrapped, "https://mf.myhost.dev", "s3cr3t!"),
            wrapped
        );
        // Magnet URLs stay untouched
        let mag = "magnet:?xt=urn:btih:0123456789abcdef";
        assert_eq!(wrap_mediaflow_stream_url(mag, "https://mf.myhost.dev", "pw"), mag);

        // Legacy config JSON without mediaflow_* fields deserializes cleanly.
        let legacy: StremioMagnetConfig =
            serde_json::from_str(r#"{"rqbit_enabled":true,"rqbit_url":"http://127.0.0.1:3030"}"#)
                .unwrap();
        assert!(legacy.mediaflow_proxy_url.is_empty());
        assert!(legacy.mediaflow_api_password.is_empty());

        let tmp_dir = std::env::temp_dir().join(format!(
            "biro_mf_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.save_rqbit_settings(
            false,
            "http://127.0.0.1:3030".into(),
            false,
            true,
            Some("https://mf.myhost.dev/".into()),
            Some("my_secret_pw_999".into()),
        )
        .unwrap();
        let summary = mgr.ui_summary_json();
        assert_eq!(
            summary["stremio_magnet"]["mediaflow_proxy_url"],
            "https://mf.myhost.dev"
        );
        assert_eq!(summary["stremio_magnet"]["has_mediaflow_password"], true);
        assert!(!summary["stremio_magnet"]["mediaflow_api_password_masked"]
            .as_str()
            .unwrap()
            .contains("secret_pw"));
        assert_eq!(summary["stremio_magnet"]["presets"].as_array().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn torrent_cache_dir_is_configurable_and_defaults_to_data_torrents() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "biro_tcache_test_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        assert_eq!(mgr.torrent_cache_dir(), tmp_dir.join("torrents"));

        let custom = tmp_dir.join("custom_p2p");
        mgr.set_torrent_cache_dir(custom.clone());
        assert_eq!(mgr.torrent_cache_dir(), custom);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn pan123_baidu_quark_and_magnet_helpers_handle_edge_cases() {
        // 123pan bare-domain TLS normalization, business error mapping, pwd extraction, and base64 params decoding
        let bare_origins = extract_123pan_candidate_origins("https://123684.com/s/abcd-1234");
        assert_eq!(bare_origins[0], "https://www.123684.com");
        assert_eq!(
            bare_origins.iter().filter(|o| o.as_str() == "https://www.123684.com").count(),
            1
        );
        assert_eq!(
            extract_123pan_candidate_origins("http://123pan.cn/s/xyz")[0],
            "https://www.123pan.cn"
        );
        assert!(pan123_business_error(5112, "分享方提取流量包不足").contains("免登录流量已耗尽"));
        assert!(pan123_business_error(5103, "not found").contains("分享已失效"));
        assert!(pan123_business_error(5104, "bad pwd").contains("提取码错误"));

        let origins = extract_123pan_candidate_origins("https://www.123865.com/s/abcd-1234?pwd=Xy99");
        assert_eq!(origins[0], "https://www.123865.com");
        assert!(origins.iter().any(|o| o == "https://www.123684.com"));
        assert!(origins.iter().any(|o| o == "https://www.123pan.cn"));
        assert_eq!(
            extract_share_passcode_from_url("https://www.123865.com/s/abcd-1234?pwd=Xy99").as_deref(),
            Some("Xy99")
        );
        assert_eq!(
            extract_share_passcode_from_url("https://www.123pan.com/s/abcd-1234#aB12").as_deref(),
            Some("aB12")
        );
        let target_dl = "https://download-cdn.123pan.cn/file/movie.mp4?auth=ok";
        let encoded_params = base64::engine::general_purpose::STANDARD.encode(target_dl);
        let redirect_url = format!(
            "https://www.123684.com/redirect?params={}",
            urlencoding_simple(&encoded_params)
        );
        assert_eq!(decode_123pan_download_url(&redirect_url), target_dl);
        assert_eq!(decode_123pan_download_url(target_dl), target_dl);

        // Media compat helper consistency across Quark / 123Pan / Baidu
        let (is_mkv, is_dv, is_hevc10, is_ddp, compat) =
            analyze_media_compat("Ne.Zha.2.2025.60FPS.2160p.WEB-DL.H265.10bit.DV.DDP5.1.Atmos.mp4");
        assert!(!is_mkv);
        assert!(is_dv);
        assert!(is_hevc10);
        assert!(is_ddp);
        assert!(!compat);
        let (mkv_flag, _, _, _, mkv_compat) = analyze_media_compat("Movie.1080p.mkv");
        assert!(mkv_flag);
        assert!(!mkv_compat);
        let (_, _, _, _, safe_compat) = analyze_media_compat("Movie.1080p.H264.AAC.mp4");
        assert!(safe_compat);

        // Quark v2/play H.264 fmp4 vs HEVC fmp4 preference when m3u8 absent
        let fmp4_list = vec![
            json!({"resolution": "4k", "video_info": {"url": "https://cdn/4k.fmp4", "format": "fmp4", "video_codec": "hevc"}}),
            json!({"resolution": "2k", "video_info": {"url": "https://cdn/2k.fmp4", "format": "fmp4", "video_codec": "h264"}}),
        ];
        let (_, chosen_fmp4, fmp4_is_m3u8, fmp4_compat) =
            select_best_quark_v2_play_stream_detailed(&fmp4_list, true).unwrap();
        assert_eq!(chosen_fmp4, "https://cdn/2k.fmp4");
        assert!(!fmp4_is_m3u8);
        assert!(fmp4_compat);

        // Baidu BDCLND cookie extraction & errno messages
        assert_eq!(
            extract_cookie_value("BDCLND=abc%2B123; path=/; domain=.baidu.com", "BDCLND").as_deref(),
            Some("abc%2B123")
        );
        assert_eq!(normalize_baidu_bdclnd("abc+123/=="), "abc%2B123%2F%3D%3D");
        assert_eq!(
            upsert_cookie_pair("BDUSS=111; BDCLND=old; STOKEN=222", "BDCLND", "newval"),
            "BDUSS=111; STOKEN=222; BDCLND=newval"
        );
        assert!(baidu_errno_message(-21, "读取").contains("失效"));
        assert!(baidu_errno_message(-9, "读取").contains("失效"));
        assert!(baidu_errno_message(-6, "读取").contains("Cookie"));
        assert!(baidu_errno_message(12, "转存").contains("空间不足"));

        // Quark DV/HEVC-10bit detection & m3u8 preference for web/mobile
        assert!(is_dolby_vision_filename("Dune.Part.Two.2160p.DV.HDR.MP4"));
        assert!(is_dolby_vision_filename("Movie.DoVi.2160p.mkv"));
        assert!(!is_dolby_vision_filename("Adventure.Time.1080p.mp4"));
        assert!(is_hevc_or_10bit_filename("Movie.2160p.HEVC.10bit.mp4"));
        let v2_list = vec![
            json!({"resolution": "4k", "video_info": {"url": "https://cdn/raw.fmp4", "format": "fmp4"}}),
            json!({"resolution": "2k", "video_info": {"url": "https://cdn/safe.m3u8", "format": "m3u8"}}),
        ];
        let (_, chosen_web, web_is_m3u8) = select_best_quark_v2_play_stream(&v2_list, true).unwrap();
        assert_eq!(chosen_web, "https://cdn/safe.m3u8");
        assert!(web_is_m3u8);
        let (_, chosen_desk, desk_is_m3u8) = select_best_quark_v2_play_stream(&v2_list, false).unwrap();
        assert_eq!(chosen_desk, "https://cdn/raw.fmp4");
        assert!(!desk_is_m3u8);

        // Magnet validation, btih extraction & season-pack single-episode picking
        assert_eq!(
            extract_magnet_btih("  magnet:?xt=urn:btih:0123456789ABCDEF0123456789ABCDEF01234567&dn=test  ").as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
        assert!(extract_magnet_btih("http://example.com/a.torrent").is_none());
        assert!(extract_magnet_btih("magnet:?dn=nohash").is_none());
        let pack_entries = vec![
            (
                "0".to_string(),
                json!({"idx": 0, "file_name": "Renegade.Immortal.S01E01.2160p.WEB-DL.HEVC.mkv", "size": 1_200_000_000u64}),
            ),
            (
                "1".to_string(),
                json!({"idx": 1, "file_name": "Renegade.Immortal.S01E99.2160p.WEB-DL.HEVC.mkv", "size": 2_500_000_000u64}),
            ),
        ];
        let (_, ep1) = pick_best_video_for_episode(&pack_entries, Some(1)).unwrap();
        assert_eq!(ep1.get("idx").and_then(|v| v.as_u64()), Some(0));

        // Torrentio / Stremio seeder count parsing (filters out 0-seeder dead magnets)
        assert_eq!(parse_stremio_seeders("Torrentio 4k DV | 👤 142 💾 18.4 GB"), Some(142));
        assert_eq!(parse_stremio_seeders("MediaFusion 👤0 💾 12 GB"), Some(0));
        assert_eq!(parse_stremio_seeders("Direct HTTPS Stream"), None);
    }

    #[test]
    fn share_probe_3state_retains_unknown_and_only_drops_confirmed_dead() {
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 0, "data": {"stoken": "ok_tok"}})),
            Ok("ok_tok".to_string())
        );
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 41004, "message": "分享链接已失效"})),
            Err(ShareProbeStatus::ConfirmedDead)
        );
        assert_eq!(
            classify_quark_uc_token_response(429, &json!({"code": 429, "message": "请求过于频繁"})),
            Err(ShareProbeStatus::Unknown)
        );
        assert_eq!(
            classify_quark_uc_token_response(503, &json!({"code": 503})),
            Err(ShareProbeStatus::Unknown)
        );
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 41028, "message": "操作频繁，请稍后重试"})),
            Err(ShareProbeStatus::Unknown)
        );
        // Login-gated (31001 or login/rate/busy message) must classify as Unknown, never ConfirmedDead.
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 31001, "message": "require login"})),
            Err(ShareProbeStatus::Unknown)
        );
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 41004, "message": "请先登录后查看"})),
            Err(ShareProbeStatus::Unknown)
        );
        assert_eq!(
            classify_quark_uc_token_response(200, &json!({"code": 41008, "message": "rate limit busy"})),
            Err(ShareProbeStatus::Unknown)
        );

        let mk_hit = |id: &str, score: i32| PanSouHit {
            provider: "quark".into(),
            title: format!("Title {id}"),
            share_url: format!("https://pan.quark.cn/s/{id}"),
            passcode: String::new(),
            quality_tag: "4K".into(),
            quality_score: score,
            source_note: "tg".into(),
            can_direct_play: true,
            verified_alive: false,
        };
        let (kept, dead_count) = apply_probe_outcomes(
            vec![
                (mk_hit("unk_high", 100), ShareProbeStatus::Unknown),
                (mk_hit("dead_one", 95), ShareProbeStatus::ConfirmedDead),
                (mk_hit("alive_mid", 80), ShareProbeStatus::Alive),
            ],
            Vec::new(),
        );
        assert_eq!(dead_count, 1);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].share_url, "https://pan.quark.cn/s/alive_mid");
        assert!(kept[0].verified_alive);
        assert_eq!(kept[1].share_url, "https://pan.quark.cn/s/unk_high");
        assert!(!kept[1].verified_alive);
    }

    #[test]
    fn upsert_cloud_drive_auto_enables_pansou_and_atomic_persist_recovers_corrupt() {
        let tmp_dir =
            std::env::temp_dir().join(format!("biro_hub_atomic_{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp_dir);

        // Save PanSou with api_url set but enabled = false, then bind a drive -> auto-enables.
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.save_pansou_settings(false, "https://so.example.test/".into(), true, None)
            .unwrap();
        assert!(!mgr.snapshot().pansou.enabled);
        let updated = mgr
            .upsert_cloud_drive(CloudDriveAccount {
                id: "drive:quark:auto".into(),
                provider: "quark".into(),
                label: "我的夸克".into(),
                enabled: true,
                credential: "cookie_abc_123456".into(),
                endpoint_url: String::new(),
                status: "已授权".into(),
                last_checked_ms: None,
            })
            .unwrap();
        assert!(updated.pansou.enabled);

        // Verify atomic temp file was cleaned up and a fresh manager reloads cleanly.
        let cfg_path = tmp_dir.join("biro_hub_config.json");
        assert!(cfg_path.exists());
        assert!(!cfg_path.with_extension("json.tmp").exists());
        let reloaded = PremiumHubManager::new(&tmp_dir);
        assert!(reloaded.snapshot().pansou.enabled);
        assert_eq!(reloaded.snapshot().pansou.drives.len(), 1);
        assert_eq!(reloaded.snapshot().pansou.drives[0].id, "drive:quark:auto");

        // Corrupt file should be backed up to `.corrupt` rather than silently discarded.
        let valid_json = std::fs::read_to_string(&cfg_path).unwrap();
        std::fs::write(&cfg_path, "{broken json").unwrap();
        let after_corrupt = PremiumHubManager::new(&tmp_dir);
        assert!(after_corrupt.snapshot().pansou.drives.is_empty());
        let corrupt_backup = tmp_dir.join("biro_hub_config.json.corrupt");
        assert!(corrupt_backup.exists());
        assert_eq!(std::fs::read_to_string(&corrupt_backup).unwrap(), "{broken json");

        // Recovery from `.bak` when main config is missing.
        let _ = std::fs::remove_file(&cfg_path);
        let bak_path = cfg_path.with_extension("json.bak");
        std::fs::write(&bak_path, &valid_json).unwrap();
        let recovered_missing = PremiumHubManager::new(&tmp_dir);
        assert!(recovered_missing.snapshot().pansou.enabled);
        assert_eq!(recovered_missing.snapshot().pansou.drives.len(), 1);
        assert!(cfg_path.exists());

        // Recovery from `.bak` when main config is corrupt (still backs up `.corrupt` AND restores).
        std::fs::write(&cfg_path, "{corrupt again").unwrap();
        std::fs::write(&bak_path, &valid_json).unwrap();
        let recovered_corrupt = PremiumHubManager::new(&tmp_dir);
        assert!(recovered_corrupt.snapshot().pansou.enabled);
        assert_eq!(recovered_corrupt.snapshot().pansou.drives[0].id, "drive:quark:auto");
        assert_eq!(std::fs::read_to_string(&corrupt_backup).unwrap(), "{corrupt again");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn search_pansou_with_stats_respects_enabled_false_toggle() {
        let tmp_dir =
            std::env::temp_dir().join(format!("biro_hub_disabled_{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.save_pansou_settings(false, "https://so.example.test".into(), true, None)
            .unwrap();
        let err = mgr.search_pansou_with_stats("沙丘", true).await.unwrap_err();
        assert!(err.contains("开关未开启"));
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn parse_pansou_response_supports_multi_formats_and_provider_aliases() {
        let mut enabled = HashSet::new();
        enabled.insert("aliyun".to_string());
        enabled.insert("quark".to_string());

        // Root-level merged_by_type with provider aliases
        let root_merged = json!({
            "merged_by_type": {
                "alipan": [{"url": "https://www.alipan.com/s/abc12345", "note": "沙丘2 4K Remux", "pwd": "abcd"}],
                "123pan": [{"url": "https://www.123pan.com/s/xyz98765", "title": "沙丘2 2160p HDR"}]
            }
        });
        let hits1 = parse_pansou_response(&root_merged, &enabled);
        assert_eq!(hits1.len(), 2);
        assert!(hits1.iter().any(|h| h.provider == "aliyun" && h.can_direct_play && h.passcode == "abcd"));
        assert!(hits1.iter().any(|h| h.provider == "123" && h.can_direct_play));

        // /data/results with nested links[] and URL-based provider inference
        let results_nested = json!({
            "data": {
                "results": [
                    {
                        "title": "沙丘2 4K 杜比视界",
                        "links": [
                            {"type": "", "url": "https://pan.quark.cn/s/11223344aabb", "code": "9999"}
                        ]
                    }
                ]
            }
        });
        let hits2 = parse_pansou_response(&results_nested, &enabled);
        assert_eq!(hits2.len(), 1);
        assert_eq!(hits2[0].provider, "quark");
        assert_eq!(hits2[0].passcode, "9999");
        assert!(hits2[0].can_direct_play);
    }

    #[test]
    fn pansou_api_token_persists_masks_and_clears_cleanly() {
        let tmp_dir =
            std::env::temp_dir().join(format!("biro_hub_token_{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.save_pansou_settings_with_token(
            true,
            "https://so.example.test".into(),
            true,
            None,
            Some("secret-bearer-token-123456".into()),
            false,
        )
        .unwrap();
        let summary = mgr.ui_summary_json();
        assert_eq!(summary["pansou"]["has_api_token"], json!(true));
        assert_eq!(summary["pansou"]["pending_temp_count"], json!(0));
        assert_eq!(summary["pansou"]["active_temp_count"], json!(0));

        // Updating without api_token preserves existing token
        mgr.save_pansou_settings_with_token(true, "https://so.example.test".into(), true, None, None, false)
            .unwrap();
        assert_eq!(mgr.snapshot().pansou.api_token, "secret-bearer-token-123456");

        // Explicit clear removes token
        mgr.save_pansou_settings_with_token(true, "https://so.example.test".into(), true, None, None, true)
            .unwrap();
        assert!(mgr.snapshot().pansou.api_token.is_empty());
        assert_eq!(mgr.ui_summary_json()["pansou"]["has_api_token"], json!(false));
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn pansou_bearer_auth_no_truncation_and_timeout_does_not_poison_detail_cache() {
        use axum::{routing::get, Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_c = calls.clone();
        let app = Router::new().route(
            "/api/search",
            get(move |headers: axum::http::HeaderMap| {
                let c = calls_c.clone();
                async move {
                    let n = c.fetch_add(1, Ordering::SeqCst);
                    let auth = headers
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth != "Bearer my-pan-token" {
                        return (axum::http::StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized"})));
                    }
                    // First call sleeps 300ms (triggers short 120ms detail timeout); second returns immediately.
                    if n == 0 {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                    }
                    let items: Vec<Value> = (0..22)
                        .map(|i| {
                            json!({
                                "url": format!("https://www.alipan.com/s/share{:06}", i),
                                "note": format!("沙丘2 4K HDR #{i}")
                            })
                        })
                        .collect();
                    (
                        axum::http::StatusCode::OK,
                        Json(json!({ "data": { "merged_by_type": { "aliyun": items } } })),
                    )
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let tmp_dir =
            std::env::temp_dir().join(format!("biro_hub_mock_{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.save_pansou_settings_with_token(
            true,
            format!("http://{addr}"),
            true,
            None,
            Some("my-pan-token".into()),
            false,
        )
        .unwrap();

        // 1. Short budget times out — MUST NOT poison detail_premium_cache or trip cooldown!
        let (s1, h1, _) = mgr
            .resolve_premium_for_detail_with_budget("沙丘2", "movie", None, 120, 120, 120)
            .await;
        assert!(s1.is_empty() && h1.is_empty());

        // 2. Subsequent call with sufficient budget succeeds and returns un-truncated hits (probe_budget=0 skips live quark HTTP)
        let res = mgr.search_pansou_with_stats_budget("沙丘2", false, 0).await.unwrap();
        assert_eq!(res.hits.len(), 22);

        // 3. Detail call now hits warm pansou_cache and returns playable 4K PanSou lines!
        let (s2, h2, _) = mgr
            .resolve_premium_for_detail_with_budget("沙丘2", "movie", None, 3000, 500, 500)
            .await;
        assert!(!s2.is_empty());
        assert_eq!(h2.len(), 12);
        assert!(s2.iter().any(|st| st.source_kind == "pansou" && st.url.starts_with("biro-hub://pansou")));

        srv.abort();
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn tg_channel_html_parser_extracts_quark_baidu_and_123_shares() {
        let html = r#"
          <div class="tgme_widget_message_text js-message_text" dir="auto">
            名称：仙逆 4K HDR 全173集 国漫<br/>
            夸克：<a href="https://pan.quark.cn/s/abc123456789">https://pan.quark.cn/s/abc123456789</a><br/>
            百度：https://pan.baidu.com/s/1xyz987654321 提取码：ab12<br/>
            123：https://www.123684.com/s/9876-54321
          </div>
        "#;
        let enabled: HashSet<String> = ["quark", "baidu", "123"].into_iter().map(String::from).collect();
        let hits = parse_tg_channel_html_to_pansou_hits(html, "Quark_Movies", &enabled);
        assert_eq!(hits.len(), 3);
        assert!(hits.iter().any(|h| h.provider == "quark" && h.can_direct_play));
        assert!(hits.iter().any(|h| h.provider == "baidu" && h.passcode == "ab12" && h.can_direct_play));
        assert!(hits.iter().any(|h| h.provider == "123" && h.share_url.contains("123684.com")));
    }

    #[tokio::test]
    async fn icp_blocked_pansou_node_fails_fast_with_clear_message() {
        use axum::{routing::get, Router};
        let app = Router::new().route(
            "/api/search",
            get(|| async { "<html><head><title>Non-compliance ICP Filing</title></head><body>Blocked</body></html>" }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let tmp_dir = std::env::temp_dir().join(format!("biro_icp_test_{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        let err = mgr.fetch_pansou_once(&format!("http://{addr}"), "仙逆", "").await.unwrap_err();
        assert!(err.contains("拦截网页"), "unexpected err: {err}");
        srv.abort();
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[tokio::test]
    async fn openlist_resolve_fetches_fs_get_and_handles_empty_string_header() {
        use axum::{routing::post, Json, Router};

        let app = Router::new().route(
            "/api/fs/get",
            post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
                let auth = headers
                    .get(axum::http::header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                assert_eq!(auth, "ol-token-123");
                assert_eq!(body["path"], "/Movies/Dune.2.2160p.mkv");
                Json(json!({
                    "code": 200,
                    "data": {
                        "name": "Dune.2.2160p.mkv",
                        "raw_url": "https://cdn.cloud.example/signed/dune2.mkv",
                        "header": ""
                    }
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let tmp_dir =
            std::env::temp_dir().join(format!("biro_hub_ol_{}", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let mgr = PremiumHubManager::new(&tmp_dir);
        mgr.upsert_cloud_drive(CloudDriveAccount {
            id: "drive:openlist:1".into(),
            provider: "openlist".into(),
            label: "我的 OpenList".into(),
            enabled: true,
            credential: "ol-token-123".into(),
            endpoint_url: format!("http://{addr}"),
            status: "已授权".into(),
            last_checked_ms: None,
        })
        .unwrap();

        let res = mgr
            .resolve_cloud_share_direct(
                "openlist",
                &format!("http://{addr}/d/Movies/Dune.2.2160p.mkv"),
                "",
                "沙丘2",
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(res["ok"], json!(true));
        assert_eq!(res["stream_url"], json!("https://cdn.cloud.example/signed/dune2.mkv"));
        assert_eq!(res["file_name"], json!("Dune.2.2160p.mkv"));
        assert_eq!(res["is_mkv"], json!(true));

        srv.abort();
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
