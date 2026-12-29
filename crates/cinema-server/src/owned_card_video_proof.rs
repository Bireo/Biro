//! Narrow proof for the explicitly authorized local whole-card operation.
//! Neither empty generic track lists nor a nominal FPS establish silence or
//! adjacent decoded frames. Verify one short H.264 MP4 via a sealed ffprobe,
//! positively enumerate every stream and every decoded presentation timestamp.
use serde_json::Value;
use std::{path::Path, sync::atomic::AtomicBool, time::Duration};

const MAX_FRAMES: usize = 3600;
const MAX_DURATION_US: u64 = 120_000_000;
const MAX_PIXELS: u64 = 960 * 540;
const MAX_SOURCE_BYTES: u64 = 256 * 1024 * 1024;
const SOURCE_FORMAT: &str = "mov,mp4,m4a,3gp,3g2,mj2";

#[derive(Clone, Debug, PartialEq, Eq)]
struct VideoHeader {
    duration_us: u64,
    width: u64,
    height: u64,
    frame_count: usize,
    time_base: String,
    major_brand: String,
}
#[derive(Debug, serde::Serialize)]
pub(crate) struct VideoOnlyProof {
    pub duration_us: u64,
    pub frame_pts_us: Vec<u64>,
    pub width: u64,
    pub height: u64,
}
pub(crate) fn eligible_path(path: &str) -> bool {
    // Registration and fixed-drive ownership are checked by the caller. This
    // predicate is deliberately narrower than generic local playback support.
    Path::new(path).extension().and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
        && std::fs::metadata(path).ok().is_some_and(|m| m.is_file()
            && (1..=MAX_SOURCE_BYTES).contains(&m.len()))
}
// FFprobe renders these time fields as decimal strings, with six significant
// fractional digits. No float, exponent, sign, rounding, or absent field is
// accepted; microsecond rounding is accounted for separately at the seam.
fn time_us(v: &Value) -> Option<u64> {
    let (whole, frac) = v.as_str()?.split_once('.')?;
    if whole.is_empty() || whole.len() > 3 || frac.len() != 6
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit()) { return None; }
    whole.parse::<u64>().ok()?.checked_mul(1_000_000)?
        .checked_add(frac.parse::<u64>().ok()?)
}
fn known_time_base(v:&Value) -> Option<String> {
    let text=v.as_str()?;
    let (a,b)=text.split_once('/')?;
    if a.is_empty() || b.is_empty() || !a.bytes().all(|x|x.is_ascii_digit())
        || !b.bytes().all(|x|x.is_ascii_digit()) ||
        !(1..=1_000_000_000).contains(&a.parse::<u64>().ok()?) ||
        !(1..=1_000_000_000).contains(&b.parse::<u64>().ok()?) {return None;}
    Some(text.to_owned())
}
fn video_header(v:&Value) -> Option<VideoHeader> {
    let f=v.get("format")?.as_object()?;
    let s=v.get("streams")?.as_array()?;
    // At least one video and literally no other stream. A malformed or omitted
    // stream must not be confused with an absent audio or subtitle track.
    if f.get("nb_streams")?.as_u64()!=Some(1) || s.len()!=1 ||
        f.get("format_name")?.as_str()!=Some(SOURCE_FORMAT) ||
        time_us(f.get("start_time")?)?!=0 {return None;}
    let brand=f.get("tags")?.get("major_brand")?.as_str()?;
    if !matches!(brand,"isom"|"iso2"|"iso3"|"iso4"|"iso5"|"iso6"|"mp41"|"mp42"|"avc1") {return None;}
    let s=s[0].as_object()?;
    // Exact registered video-only MP4 subset, no declared alternate track,
    // cover art, still or thumbnail; one stream index must be zero.
    if s.get("index")?.as_u64()!=Some(0) ||
        s.get("codec_type")?.as_str()!=Some("video") ||
        s.get("codec_name")?.as_str()!=Some("h264") ||
        s.get("pix_fmt")?.as_str()!=Some("yuv420p") ||
        time_us(s.get("start_time")?)?!=0 {return None;}
    let d=s.get("disposition")?.as_object()?;
    for name in ["attached_pic","timed_thumbnails","still_image"] {
        if d.get(name)?.as_u64()!=Some(0){return None;}
    }
    let width=s.get("width")?.as_u64()?;
    let height=s.get("height")?.as_u64()?;
    if width<16||height<16||width>960||height>960||
        width.checked_mul(height)?>MAX_PIXELS||width%2!=0||height%2!=0{return None;}
    let duration=time_us(f.get("duration")?)?;
    if duration==0||duration>MAX_DURATION_US||
        time_us(s.get("duration")?)?.abs_diff(duration)>2{return None;}
    let count=s.get("nb_frames")?.as_str()?;
    if count.is_empty()||count.len()>4||!count.bytes().all(|b|b.is_ascii_digit()){return None;}
    let count=count.parse::<usize>().ok()?;
    if !(2..=MAX_FRAMES).contains(&count){return None;}
    Some(VideoHeader{duration_us:duration,width,height,frame_count:count,
        time_base:known_time_base(s.get("time_base")?)?,major_brand:brand.to_owned()})
}
fn proof_from_decoded(v:&Value, expected:&VideoHeader) -> Option<VideoOnlyProof> {
    if &video_header(v)?!=expected {return None;}
    let frames=v.get("frames")?.as_array()?;
    if frames.len()!=expected.frame_count||frames.len()>MAX_FRAMES{return None;}
    let mut pts=Vec::with_capacity(frames.len());
    let mut prior_end=None::<u64>;
    for f in frames {
        if f.get("media_type")?.as_str()!=Some("video")||
            f.get("stream_index")?.as_u64()!=Some(0)||
            f.get("width")?.as_u64()!=Some(expected.width)||
            f.get("height")?.as_u64()!=Some(expected.height)||
            f.get("pix_fmt")?.as_str()!=Some("yuv420p"){return None;}
        let start=time_us(f.get("pts_time")?)?;
        let best=time_us(f.get("best_effort_timestamp_time")?)?;
        let duration=time_us(f.get("duration_time")?)?;
        // All presentation frames must have a genuine positive duration,
        // strictly increasing PTS and contiguous intervals. Allow <=2us only
        // for FFprobe decimal representation, not a missing source frame.
        if start!=best || !(10_000..=500_000).contains(&duration) ||
            start>=expected.duration_us ||
            pts.last().is_some_and(|prev|*prev>=start) ||
            prior_end.map_or(start!=0, |end|end.abs_diff(start)>2){return None;}
        prior_end=Some(start.checked_add(duration)?);
        pts.push(start);
    }
    if prior_end?.abs_diff(expected.duration_us)>2{return None;}
    Some(VideoOnlyProof{duration_us:expected.duration_us,frame_pts_us:pts,
        width:expected.width,height:expected.height})
}
const TRACK_FIELDS: &str = "format=format_name,nb_streams,start_time,duration:format_tags=major_brand:stream=index,codec_type,codec_name,width,height,pix_fmt,start_time,duration,time_base,nb_frames:stream_disposition=attached_pic,timed_thumbnails,still_image";
fn run_probe(exe:&Path,url:&str,decode:bool,cancel:&AtomicBool)->Result<Value,String>{
    // URL is only constructed internally from the loopback port and a strict
    // registered token. Forced MOV, no external reference resolution, no file
    // or other protocol. Never accept arbitrary URLs or user-specified options.
    let mut cmd=crate::pack_runtime_trust::verified_tool_command(exe)?;
    cmd.args(["-v","error","-threads","1","-rw_timeout","5000000",
        "-f","mov","-enable_drefs","0","-use_absolute_path","0",
        "-protocol_whitelist","http,tcp","-show_format","-show_streams"]);
    let fields=if decode {
        cmd.args(["-read_intervals","%+120","-show_frames"]);
        format!("{TRACK_FIELDS}:frame=media_type,stream_index,width,height,pix_fmt,pts_time,best_effort_timestamp_time,duration_time")
    }else{TRACK_FIELDS.to_owned()};
    cmd.args(["-show_entries",&fields,"-of","json","-i",url]);
    let (success,stdout,stderr)=crate::subtitles::run_ffmpeg_owned(&mut cmd,
        Duration::from_secs(if decode{14}else{6}),Some(cancel),None)?;
    // A partial JSON on a failed probe/decoder error is not positive evidence.
    if !success||!stderr.is_empty()||stdout.len()>4*1024*1024{return Err("ffprobe_unverified".into());}
    serde_json::from_slice(&stdout).map_err(|_|"ffprobe_invalid_json".into())
}
pub(crate) fn probe_registered_video(exe:&Path,url:&str,cancel:&AtomicBool)->Result<VideoOnlyProof,String>{
    let metadata=run_probe(exe,url,false,cancel)?;
    let expected=video_header(&metadata).ok_or("video_only_mp4_not_verified")?;
    // Full decode only after bounded metadata established; actual decoded
    // frame count and complete duration must match the container. No FPS
    // interpolation or packet-order assumption, including with B frames.
    let decoded=run_probe(exe,url,true,cancel)?;
    proof_from_decoded(&decoded,&expected).ok_or_else(||"frame_timeline_unverified".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn valid()->Value {
        json!({"format":{"nb_streams":1,"format_name":SOURCE_FORMAT,"tags":{"major_brand":"isom"},"start_time":"0.000000","duration":"0.165000"},
        "streams":[{"index":0,"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p","time_base":"1/90000","width":720,"height":404,"start_time":"0.000000","duration":"0.165000","nb_frames":"3","disposition":{"attached_pic":0,"timed_thumbnails":0,"still_image":0}}],
        "frames":[
        {"media_type":"video","stream_index":0,"width":720,"height":404,"pix_fmt":"yuv420p","pts_time":"0.000000","best_effort_timestamp_time":"0.000000","duration_time":"0.050000"},
        {"media_type":"video","stream_index":0,"width":720,"height":404,"pix_fmt":"yuv420p","pts_time":"0.050000","best_effort_timestamp_time":"0.050000","duration_time":"0.040000"},
        {"media_type":"video","stream_index":0,"width":720,"height":404,"pix_fmt":"yuv420p","pts_time":"0.090000","best_effort_timestamp_time":"0.090000","duration_time":"0.075000"}
        ]})
    }
    #[test]fn decoded_vfr_timestamps_not_nominal_fps(){
        let v=valid();
        let p=proof_from_decoded(&v,&video_header(&v).unwrap()).unwrap();
        assert_eq!(p.frame_pts_us,vec![0,50_000,90_000]); assert_eq!(p.duration_us,165_000);
    }
    #[test]fn rejects_any_extra_or_unknown_or_missing_stream(){
        let good=valid();
        for kind in ["audio","subtitle","data","attachment","unknown","video",""] {
            let mut v=good.clone(); v["streams"].as_array_mut().unwrap().push(json!({"index":1,"codec_type":kind}));
            v["format"]["nb_streams"]=json!(2); assert!(video_header(&v).is_none(),"{kind}");
            v["format"]["nb_streams"]=json!(1); assert!(video_header(&v).is_none());
        }
        for field in ["index","codec_type","codec_name","pix_fmt","width","height","duration","start_time","nb_frames","time_base","disposition"] {
            let mut v=good.clone();v["streams"][0].as_object_mut().unwrap().remove(field);assert!(video_header(&v).is_none(),"{field}");
        }
        let mut v=good.clone();v["format"]["nb_streams"]=json!(0);assert!(video_header(&v).is_none());
        let mut v=good.clone();v["streams"]=json!([]);assert!(video_header(&v).is_none());
        let mut v=good.clone();v["streams"][0]["index"]=json!(1);assert!(video_header(&v).is_none());
        let mut v=good.clone();v["streams"][0]["disposition"]["attached_pic"]=json!(1);assert!(video_header(&v).is_none());
        let mut v=good.clone();v["format"]["duration"]=json!("121.000000");assert!(video_header(&v).is_none());
    }
    #[test]fn rejects_partial_pts_gap_reorder_and_metadata_change(){
        let good=valid();let header=video_header(&good).unwrap();
        for (index,key,value) in [
            (1,"pts_time",json!("0.000000")),(1,"best_effort_timestamp_time",json!("0.049999")),
            (1,"duration_time",json!("0.039000")),(2,"duration_time",json!("0.074000")),
            (0,"pts_time",json!("-0.000000")),(1,"duration_time",json!("N/A")),
            (1,"stream_index",json!(1)),(1,"media_type",json!("audio")),
            (1,"pix_fmt",json!("yuv420p10le")),(1,"width",json!(704)),
            (2,"pts_time",json!("0.050000"))
        ] {let mut v=good.clone();v["frames"][index][key]=value;assert!(proof_from_decoded(&v,&header).is_none(),"{key}");}
        let mut v=good.clone();v["frames"].as_array_mut().unwrap().pop();assert!(proof_from_decoded(&v,&header).is_none());
        let mut v=good.clone();v["streams"][0]["time_base"]=json!("1/1000");assert!(proof_from_decoded(&v,&header).is_none());
        let mut v=good.clone();v["frames"][1].as_object_mut().unwrap().remove("best_effort_timestamp_time");assert!(proof_from_decoded(&v,&header).is_none());
    }
}
