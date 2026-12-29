#[test]
fn same_title_distinct_release_year_no_cross_merge() {
 let a=raw("sA","1","Synthetic title","2001","movie",&[("Main","https://fixture.invalid/A.mp4")]);
 let b=raw("sB","2","Synthetic title","2024","movie",&[("Main","https://fixture.invalid/B.mp4")]);
 let c=raw("sC","3","Synthetic title","2001","movie",&[("Main","https://fixture.invalid/C.mp4")]);
 let out=dedup_and_merge(vec![a,b,c]);
 assert_eq!(out.len(),2);
 let y01=out.iter().find(|a|a.card.year.as_deref()==Some("2001")).unwrap();
 assert_eq!(y01.lines.len(),2);
 assert_ne!(out[0].card.id,out[1].card.id);
 let independent=dedup_and_merge(vec![raw("sC","3","Synthetic title","2001","movie",&[("Main","https://fixture.invalid/C.mp4")])]);
 assert_eq!(independent[0].card.id,y01.card.id);
}
#[test]fn one_episode_series_does_not_become_movie(){
 let out=dedup_and_merge(vec![raw("S1","1","Fixture drama","2024","series",&[("01","https://fixture.invalid/one.m3u8")])]);
 assert_eq!(out[0].card.kind,"series");
}
#[test]fn legitimate_title_is_not_quality_release_metadata(){
 for title in ["Cats","Watch","Campus","The Match", "Dutch", "AHD","BDigital"] {
  assert!(!is_low_quality_release("HD1080P",title),"{title}");
 }
 assert!(!is_low_quality_release("HDRIP 1080p","Synthetic film"));
 for marker in ["TS","TC抢先","HDCAM","HDTC","CAMRip","枪版","预告","抢先版"]{
  assert!(is_low_quality_release(marker,"Synthetic film"),"{marker}");
 }
 assert!(is_low_quality_release("","Synthetic film [CAM]"));
 assert!(is_blocked_category("伦理片","synthetic"));
}
#[test]fn group_dedup_uses_complete_exact_url_sequence(){
 let groups=parse_all_direct_play_groups("hls$$$hls$$$hls$$$hls",
 "01$https://fixture.invalid/A.m3u8#02$https://fixture.invalid/B.m3u8$$$01$https://fixture.invalid/a.m3u8#02$https://fixture.invalid/B.m3u8$$$01$https://fixture.invalid/A.m3u8#02$https://fixture.invalid/C.m3u8$$$01$https://fixture.invalid/A.m3u8#02$https://fixture.invalid/B.m3u8");
 assert_eq!(groups.len(),3);
 assert!(groups.iter().any(|(_,e)|e[0].1.ends_with("/a.m3u8")));
 assert!(groups.iter().any(|(_,e)|e[1].1.ends_with("/C.m3u8")));
}
#[test]fn episode_mapping_never_shifts_on_sparse_or_scrambled_lines(){
 let a=raw("sA","1","Fixture drama","2024","series",&[("02","https://fixture.invalid/A2.m3u8"),("03","https://fixture.invalid/A3.m3u8")]);
 let b=raw("sB","2","Fixture drama","2024","series",&[("EP03","https://fixture.invalid/B3.mp4"),("EP01","https://fixture.invalid/B1.mp4"),("EP02","https://fixture.invalid/B2.mp4")]);
 let out=dedup_and_merge(vec![a,b]);
 let (episodes,_)=build_vod_detail_parts(&out[0]);
 assert_eq!(episodes.len(),3);
 assert_eq!(episodes.iter().map(|e|e.episode).collect::<Vec<_>>(),vec![1,2,3]);
 let urls=|n| {let e=episodes.iter().find(|e|e.episode==n).unwrap();let mut u=e.streams.iter().map(|s|s.url.as_str()).collect::<Vec<_>>();u.sort();u};
 assert_eq!(urls(1),vec!["https://fixture.invalid/B1.mp4"]);
 assert_eq!(urls(2),vec!["https://fixture.invalid/A2.m3u8","https://fixture.invalid/B2.mp4"]);
 assert_eq!(urls(3),vec!["https://fixture.invalid/A3.m3u8","https://fixture.invalid/B3.mp4"]);
}
#[test]fn titles_preserve_real_words_and_sequel_numbers(){
 assert_ne!(normalize_dedup_title("BDigital"),normalize_dedup_title("igital"));
 assert_ne!(normalize_dedup_title("Future 2024"),normalize_dedup_title("Future 2025"));
 assert_ne!(normalize_dedup_title("Future 2"),normalize_dedup_title("Future 3"));
 assert_eq!(normalize_dedup_title("沙丘2 1080P 国语"),normalize_dedup_title("沙丘2"));
 assert_eq!(normalize_dedup_title("沙丘2（国英双语）"),normalize_dedup_title("沙丘2"));
}
#[test]fn deterministic_equal_score_order_independent_of_arrival(){
 let a=raw("b","1","Fixture movie","2024","movie",&[("Main","https://fixture.invalid/B.mp4")]);
 let b=raw("a","2","Fixture movie","2024","movie",&[("Main","https://fixture.invalid/A.mp4")]);
 let xs=dedup_and_merge(vec![a.clone(),b.clone()]);let ys=dedup_and_merge(vec![b,a]);
 assert_eq!(xs[0].lines.iter().map(|l|l.source_id.as_str()).collect::<Vec<_>>(),ys[0].lines.iter().map(|l|l.source_id.as_str()).collect::<Vec<_>>());
}
fn raw(source:&str,id:&str,title:&str,year:&str,kind:&str,eps:&[(&str,&str)])->ParsedVodRaw {
 let mut src=VodSourceConfig{id:source.to_string(),name:source.to_string(),api_url:"https://fixture.invalid/catalog".into(),enabled:true,ad_free:false,priority:30,last_latency_ms:None,status:"unknown".into()};
 src.last_latency_ms=Some(100);
 let type_name=if kind=="series"{"电视剧"}else{"电影"};
 let play=eps.iter().map(|(l,u)|format!("{l}${u}")).collect::<Vec<_>>().join("#");
 let obj=serde_json::json!({"vod_id":id,"vod_name":title,"vod_year":year,"type_name":type_name,
 "vod_remarks":"HD1080P","vod_play_from":"hls","vod_play_url":play,"vod_actor":"Fixture Actor"});
 parse_vod_entry_multi(&obj,&src,false,Some(100)).unwrap().remove(0)
}
#[test]
#[ignore]
fn synthetic_100k_records() {
 let start=std::time::Instant::now();
 let mut rows=Vec::with_capacity(100_000);
 for i in 0..100_000u32 {
  let src=format!("source{}",i%10);let id=i.to_string();let title=format!("Synthetic Work {}",i/5);
  let year=if (i/5)%2==0{"2001"}else{"2020"};
  let url=format!("https://fixture.invalid/own/{i}.mp4");
  rows.push(raw(&src,&id,&title,year,"movie",&[("Main",&url)]));
 }
 let parsed=start.elapsed();
 let merge_start=std::time::Instant::now();let result=dedup_and_merge(rows);
 eprintln!("records=100000 grouped={} lines={} parse_ms={} merge_ms={}",result.len(),result.iter().map(|a|a.lines.len()).sum::<usize>(),parsed.as_millis(),merge_start.elapsed().as_millis());
 assert_eq!(result.len(),20_000);
 assert_eq!(result.iter().map(|a|a.lines.len()).sum::<usize>(),100_000);
}

#[test]fn source_scoped_unknown_identity_and_line_suffixes(){
 let a=raw("vod:guangsu","one","Unknown year work","","series",&[("1","https://fixture.invalid/a.m3u8")]);
 let b=raw("vod:great","two","Unknown year work","","series",&[("1","https://fixture.invalid/b.m3u8")]);
 assert_ne!(vod_work_id(&a),vod_work_id(&b));
 assert_eq!(vod_line_base_id(&a.line.source_id),"vod:guangsu");
 assert_eq!(vod_line_base_id("vod:great"),"vod:great");
 assert_eq!(vod_line_base_id(&format!("{}:g2:ep:s1e1",a.line.source_id)),"vod:guangsu");
 let same=raw("vod:guangsu","one","Unknown year work","","series",&[("1","https://fixture.invalid/new.m3u8")]);
 assert_eq!(vod_work_id(&a),vod_work_id(&same));
 assert_eq!(dedup_and_merge(vec![a,b]).len(),2);
}
#[test]fn duplicate_labels_no_ambiguous_episode_and_specials_are_local(){
 let a=raw("a","1","Fixture special","2024","series",&[("01","https://fixture.invalid/a1.mp4"),("EP01","https://fixture.invalid/a1other.mp4"),("特别篇","https://fixture.invalid/as.mp4")]);
 let b=raw("b","2","Fixture special","2024","series",&[("01","https://fixture.invalid/b1.mp4"),("特别篇","https://fixture.invalid/bs.mp4")]);
 let out=dedup_and_merge(vec![a,b]);let (eps,_)=build_vod_detail_parts(&out[0]);
 assert_eq!(eps.len(),3);assert_eq!(eps[0].streams.len(),1);assert!(eps[0].streams[0].url.ends_with("/b1.mp4"));
 assert!(eps[1..].iter().all(|e|e.episode==0&&e.streams.len()==1));assert_ne!(eps[1].id,eps[2].id);
}

#[test]fn quality_badges_only_source_declared(){
 assert_eq!(infer_quality_badge("更新至第8集","Example4K1080P"),"清晰度未验证");
 assert_eq!(infer_quality_badge("正片","4K"),"清晰度未验证");
 assert_eq!(infer_quality_badge("HD","Provider"),"HD（来源标称）");
 assert_eq!(infer_quality_badge("HD1080P中字","Provider"),"1080P（来源标称）");
 assert_eq!(infer_quality_badge("2160p","Provider"),"4K（来源标称）");
 assert_eq!(infer_quality_badge("HD720P","Provider"),"720P（来源标称）");
 assert_eq!(infer_quality_badge("高清","Provider"),"HD（来源标称）");
 assert!(!infer_quality_badge("第1080集","4K").contains("1080P"));
}
