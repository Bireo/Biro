//! Bounded evidence from the authorized input and the actual post-filter output.
use super::*;
use std::collections::HashMap;
type Props=HashMap<String,Value>;
pub(super) const INPUT:&[&str]=&["path","vo-configured","current-vo","video-dec-params","video-params","container-fps"];
pub(super) const OUTPUT:&[&str]=&["path","vo-configured","current-vo","video-dec-params","video-params","video-out-params","container-fps","vf","vf-metadata/biro_r73_pts","time-pos"];
// Art alone has a deliberately narrower verified codec and current output domain.
pub(super) const ART_INPUT:&[&str]=&["path","vo-configured","current-vo","video-dec-params","video-params","video-out-params","container-fps","video-format"];
pub(super) const ART_OUTPUT:&[&str]=&["path","vo-configured","current-vo","video-dec-params","video-params","video-out-params","container-fps","video-format","vf","vf-metadata/biro_r73_pts","time-pos"];
pub(super) fn input_keys(art:bool)->&'static [&'static str]{if art{ART_INPUT}else{INPUT}}
const CLOCK:&str="@biro_r73_pts:lavfi=[scdet=threshold=0]";
// scdet at threshold zero leaves all pixels alone and exports the incoming AVFrame PTS
// as lavfi.scd.time for EVERY output, before presentation. No stdout/files/frame uploads.
#[derive(Clone,Debug)]pub(super) struct Bound {path:String,files:Vec<String>,primary:u8,transfer:u8,w:u64,h:u64,spatial:bool,temporal:bool,art:bool}
fn dims(x:&Value)->Option<(u64,u64)>{Some((x.get("w")?.as_u64()?,x.get("h")?.as_u64()?))}
// DXGI NV12 and decoded planar yuv420p have identical Y, U, V code
// depths, subsampling and U/V order. This is a storage layout conversion,
// not a color conversion. Never treat unknown formats as equal.
fn art420(x:&Value)->Option<u8>{
 let packing=x.get("pixelformat")?.as_str()?;
 let fmt=if packing=="d3d11"{x.get("hw-pixelformat")?.as_str()?}else{packing};
 match fmt {"nv12"|"yuv420p"=>Some(8),"yuv420p10le"=>Some(10),_=>None}
}
fn color(x:&Value)->Option<(u8,u8)>{
    if x.get("primaries")?.as_str()?!="bt.709" || x.get("colormatrix")?.as_str()?!="bt.709" || !matches!(x.get("colorlevels")?.as_str()?, "limited"|"full"){return None;}
    Some((1,match x.get("gamma")?.as_str()?{"bt.1886"=>1,"srgb"=>13,_=>return None}))
}
fn eligible_8bit(x:&Value)->bool{
    // Hardware views expose their software surface format separately. Never
    // infer bit depth from resolution, transfer, or the pixel format we output.
    let p=x.get("pixelformat").and_then(Value::as_str);
    matches!(p,Some("yuv420p"|"nv12"))||
        (matches!(p,Some("d3d11"|"d3d11va_vld"))&&matches!(x.get("hw-pixelformat").and_then(Value::as_str),Some("yuv420p"|"nv12")))
}
pub(super) fn manual_source_ready(p:&Props,path:&str)->bool{
    let fps=p.get("container-fps").and_then(Value::as_f64);
    signal(p,path).is_some() && fps.is_some_and(|n|n.is_finite()&&(1.0..=24.1).contains(&n))
}
fn signal<'a>(p:&'a Props,path:&str)->Option<((u64,u64),(u8,u8))>{
    if p.get("path")?.as_str()?!=path||p.get("vo-configured")?.as_bool()!=Some(true)||p.get("current-vo")?.as_str()!=Some("gpu-next"){return None;}
    let raw=p.get("video-dec-params")?;let active=p.get("video-params")?;let size=dims(raw)?;let c=color(raw)?;
    if raw.get("chroma-location").and_then(Value::as_str)!=Some("mpeg2/4/h264")||raw.get("chroma-location")!=active.get("chroma-location")||raw.get("colorlevels").and_then(Value::as_str)!=Some("limited")||c!=(1,1){return None;}
    if !eligible_8bit(raw)||!eligible_8bit(active)||dims(active)!=Some(size)||color(active)!=Some(c)||raw.get("colorlevels")!=active.get("colorlevels")||size.0.min(size.1)==0||size.0.min(size.1)>180||size.0.max(size.1)>320{return None;}
    Some((size,c))
}
// Source evidence captured from the CURRENT owned decoder, not browser dimensions.
pub(super) fn art_relaunch_signal(p:&Props,path:&str)->Option<(u32,u32)>{
 let ((w,h),c)=signal(p,path)?;
 let raw=p.get("video-dec-params")?;let active=p.get("video-params")?;let out=p.get("video-out-params")?;
 if (w,h)!=(320,180)||c!=(1,1)||p.get("video-format")?.as_str()? != "h264"||(p.get("container-fps")?.as_f64()?-24.0).abs()>0.001{return None;}
 if color(out)!=Some(c)||!matches!(dims(out),Some((320,180))|Some((640,360))){return None;}
 for x in [raw,active,out]{
  if art420(x)!=Some(8)||x["chroma-location"]!="mpeg2/4/h264"||x["colorlevels"]!="limited"{return None;}
 }
 Some((w as u32,h as u32))
}

pub(super) fn bind(p:&Props,path:&str,env:&NativeLaunchEnv<'_>,plan:&ResolvedNativeLaunchPlan)->Option<Bound>{
    let ((w,h),(primary,transfer))=signal(p,path)?;
    let art=crate::packs::artcnn_dml_id(&plan.effective_super_res).is_some();
    if art&&art_relaunch_signal(p,path).is_none(){return None;}
    if plan.effective_super_res=="span_onnx"&&!manual_source_ready(p,path){return None;}
    let temporal=matches!(plan.effective_interp.as_str(),"rife_v4_26_heavy"|"rife_v4_25_lite");
    let spatial=art||matches!(plan.effective_super_res.as_str(),"real_esrgan_onnx"|"span_onnx");
    let mut files=Vec::new();
    let norm=|x:&Path|x.to_string_lossy().replace('\\',"/");
    if temporal{let fps=p.get("container-fps")?.as_f64()?;if !(15.0..55.2).contains(&fps){return None;}files.push(norm(if plan.effective_interp=="rife_v4_26_heavy"{env.rife_heavy_vpy?}else{env.rife_vpy?}));}
    if spatial{files.push(norm(if art{env.artcnn_dml_vpy?}else if plan.effective_super_res=="real_esrgan_onnx"{env.l4_realesrgan_vpy?}else{env.l4_span_vpy?}));}
    if files.is_empty()||files.len()!=plan.vf_entries.len(){return None;}
    Some(Bound{path:path.to_owned(),files,primary,transfer,w,h,spatial,temporal,art})
}
impl Bound{
    fn hint(&self)->String{format!("biro-color-v1-{}-{}",self.primary,self.transfer)}
    pub(super) fn chain(&self)->String{
        let mut s=self.files.iter().map(|f|format!("{}:buffered-frames=4:concurrent-frames=2:user-data={}",format_vapoursynth_vf(Path::new(f)),self.hint())).collect::<Vec<_>>();
        if self.temporal{s.push(CLOCK.into());}s.join(",")
    }
    pub(super) fn temporal(&self)->bool{self.temporal}
    pub(super) fn spatial(&self)->bool{self.spatial}
    pub(super) fn output_keys(&self)->&'static [&'static str]{if self.art{ART_OUTPUT}else{OUTPUT}}
    pub(super) fn valid(&self,p:&Props)->bool{
        if self.spatial&&!manual_source_ready(p,&self.path){return false;}
        if self.art&&art_relaunch_signal(p,&self.path).is_none(){return false;}
        let expected_size=if self.spatial{(self.w*2,self.h*2)}else{(self.w,self.h)};
        if signal(p,&self.path)!=Some(((self.w,self.h),(self.primary,self.transfer)))||p.get("video-out-params").and_then(dims)!=Some(expected_size){return false;}
        let Some(out)=p.get("video-out-params") else{return false;};
        if !eligible_8bit(out)||color(out)!=Some((self.primary,self.transfer))||out.get("colorlevels")!=p["video-dec-params"].get("colorlevels")||out.get("chroma-location")!=p["video-dec-params"].get("chroma-location"){return false;}
        let Some(filters)=p.get("vf").and_then(Value::as_array)else{return false;};
        if filters.len()!=self.files.len()+usize::from(self.temporal){return false;}
        for(f,name)in filters.iter().zip(&self.files){
            if f["name"]!="vapoursynth"||f["enabled"]!=true||f["params"]["file"].as_str().map(|p|p.replace('\\',"/")).as_ref()!=Some(name)||f["params"]["user-data"].as_str()!=Some(self.hint().as_str()){return false;}
        }
        !self.temporal||filters.last().is_some_and(|f|f["enabled"]==true&&f["label"]=="biro_r73_pts"&&f["name"]=="lavfi"&&f["params"]["graph"]=="scdet=threshold=0")
    }
}
#[derive(Default)]pub(super) struct Steps{last:Option<f64>,singles:u8,transitions:u8}
impl Steps{
    pub(super) fn add(&mut self,x:f64)->bool{
        if !x.is_finite()||x<0.0{*self=Self::default();return false;}
        if let Some(prev)=self.last{
            let delta=x-prev;
            if delta.abs()<0.000001{return self.singles>=6&&self.transitions>=9;}
            let frames=(delta*60.0).round();
            if !(1.0..=12.0).contains(&frames)||(delta-frames/60.0).abs()>0.00005{*self=Self::default();}
            else{self.transitions=self.transitions.saturating_add(1);if frames==1.0{self.singles=self.singles.saturating_add(1);}}
        }
        self.last=Some(x);self.singles>=6&&self.transitions>=9
    }
}
pub(super) fn pts(p:&Props)->Option<f64>{let n=p.get("vf-metadata/biro_r73_pts")?.get("lavfi.scd.time")?;n.as_str()?.parse::<f64>().ok().filter(|v|v.is_finite()&&*v>=0.0)}
pub(super) fn confirm(b:&Bound,deadline:std::time::Instant,alive:impl Fn()->bool)->bool{
    let mut steps=Steps::default();let mut art_pos=None;
    while std::time::Instant::now()<deadline&&alive(){
        let p=ipc::reconfigure_properties(b.output_keys(),deadline);
        if b.valid(&p){if b.art{
            if let Some(pos)=p.get("time-pos").and_then(Value::as_f64).filter(|n|n.is_finite()&&*n>=0.0){
                if art_pos.is_some_and(|prev:f64|pos-prev>=0.04&&pos-prev<1.5){return true;}
                if art_pos.is_none()||art_pos.is_some_and(|prev|pos<prev||pos-prev>=1.5){art_pos=Some(pos);}
            }
        }else if !b.temporal||pts(&p).is_some_and(|n|steps.add(n)){return true;}}else{steps=Steps::default();art_pos=None;}
        std::thread::sleep(std::time::Duration::from_millis(if b.temporal{6}else{35}));
    }false
}
#[cfg(test)] mod tests {
    use super::*;
    #[test]fn native_vs_decoded_bitdepth_fails_closed_and_color_is_source_scoped(){
        let base=json!({"w":128,"h":96,"pixelformat":"yuv420p","chroma-location":"mpeg2/4/h264","colormatrix":"bt.709","primaries":"bt.709","colorlevels":"limited","gamma":"bt.1886"});
        let path="http://127.0.0.1:1/api/media/owned-generation-a";
        let mut p=Props::from([("path".into(),json!(path)),("vo-configured".into(),json!(true)),("current-vo".into(),json!("gpu-next")),("video-dec-params".into(),base.clone()),("video-params".into(),base.clone())]);
        assert!(signal(&p,path).is_some());assert!(signal(&p,"different-generation").is_none());
        for format in ["yuv420p10","p010","p016","yuv420p16","yuv444p","unknown"]{
            p.get_mut("video-dec-params").unwrap()["pixelformat"]=json!(format);
            assert!(signal(&p,path).is_none());
        }
        p.insert("video-dec-params".into(),base.clone());
        for gamma in ["pq","hlg","unknown"]{p.get_mut("video-dec-params").unwrap()["gamma"]=json!(gamma);assert!(signal(&p,path).is_none());}
        p.insert("video-dec-params".into(),base.clone());
        p.get_mut("video-params").unwrap()["colorlevels"]=json!("full");assert!(signal(&p,path).is_none());
        p.insert("video-params".into(),base.clone());p.get_mut("video-dec-params").unwrap()["w"]=json!(1920);assert!(signal(&p,path).is_none());
        let mut v=base;v["pixelformat"]=json!("d3d11");assert!(!eligible_8bit(&v));v["hw-pixelformat"]=json!("nv12");assert!(eligible_8bit(&v));v["hw-pixelformat"]=json!("p010");assert!(!eligible_8bit(&v));
    }
    #[test]fn native_vs_observed_full_positive_then_wrong_path_padded_axis_added_filter_or_hdr_output_denied(){
        let src=json!({"w":320,"h":180,"pixelformat":"nv12","primaries":"bt.709","gamma":"bt.1886","colormatrix":"bt.709","colorlevels":"limited","chroma-location":"mpeg2/4/h264"});
        let mut out=src.clone();out["w"]=json!(640);out["h"]=json!(360);out["pixelformat"]=json!("yuv420p");
        let file="E:/owned/selected/sr_l4_span_nomosuni.vpy";
        let filt=json!({"name":"vapoursynth","enabled":true,"params":{"file":file,"user-data":"biro-color-v1-1-1"}});
        let bound=Bound{path:"owned".into(),files:vec![file.into()],primary:1,transfer:1,w:320,h:180,spatial:true,temporal:false,art:false};
        let p=Props::from([("container-fps".into(),json!(24)),("path".into(),json!("owned")),("current-vo".into(),json!("gpu-next")),("vo-configured".into(),json!(true)),("video-dec-params".into(),src.clone()),("video-params".into(),src),("video-out-params".into(),out),("vf".into(),json!([filt]))]);
        assert!(manual_source_ready(&p,"owned")&&bound.valid(&p));
        let mut z=p.clone();z.insert("container-fps".into(),json!(60));assert!(!manual_source_ready(&z,"owned"));
        let mut z=p.clone();z.insert("path".into(),json!("new-source"));assert!(!bound.valid(&z));
        let mut z=p.clone();z.get_mut("video-out-params").unwrap()["h"]=json!(180);assert!(!bound.valid(&z));
        let mut z=p.clone();z.get_mut("vf").unwrap().as_array_mut().unwrap().push(filt.clone());assert!(!bound.valid(&z));
        let mut z=p.clone();z.get_mut("vf").unwrap()[0]["enabled"]=json!(false);assert!(!bound.valid(&z));
        let mut z=p.clone();z.get_mut("vf").unwrap()[0]["params"]["file"]=json!("E:/incorrect/sr_l4_span_nomosuni.vpy");assert!(!bound.valid(&z));
        let mut z=p.clone();z.get_mut("video-out-params").unwrap()["gamma"]=json!("pq");assert!(!bound.valid(&z));
        let mut z=p.clone();z.get_mut("video-params").unwrap()["chroma-location"]=Value::Null;assert!(!bound.valid(&z));
        let mut z=p;z.get_mut("video-out-params").unwrap()["pixelformat"]=json!("p010");assert!(!bound.valid(&z));
    }
    #[test]fn native_vs_ticks_require_several_real_single_frame_steps(){let mut st=Steps::default();for n in 0..50{assert!(!st.add(n as f64/24.0));}let mut st=Steps::default();for n in 0..50{assert!(!st.add(n as f64/30.0));}let mut st=Steps::default();for _ in 0..20{assert!(!st.add(0.0));}for n in 1..9{assert!(!st.add(n as f64/60.0));}assert!(st.add(9.0/60.0));assert!(!st.add(0.0));}
    #[test]fn native_vs_color_identifies_only_observed_supported_domain(){let mut v=json!({"colormatrix":"bt.709","primaries":"bt.709","colorlevels":"limited","gamma":"bt.1886"});assert_eq!(color(&v),Some((1,1)));v["gamma"]=json!("pq");assert_eq!(color(&v),None);v["gamma"]=json!("unknown");assert_eq!(color(&v),None);v["gamma"]=json!("srgb");v["colormatrix"]=Value::Null;assert_eq!(color(&v),None);}
}

#[cfg(test)] mod artcnn_admission {
 use super::*;
 fn sample()->(Bound,Props){
  let name="E:/owned/s/artcnn_dml_c4f16.vpy";
  let b=Bound{path:"http://127.0.0.1/owned".into(),files:vec![name.into()],primary:1,transfer:1,w:320,h:180,spatial:true,temporal:false,art:true};
  let input=json!({"w":320,"h":180,"primaries":"bt.709","colormatrix":"bt.709","gamma":"bt.1886","colorlevels":"limited","pixelformat":"yuv420p","chroma-location":"mpeg2/4/h264"});
  let mut output=input.clone();output["w"]=json!(640);output["h"]=json!(360);
  let p=Props::from([("path".into(),json!(b.path)),("vo-configured".into(),json!(true)),("current-vo".into(),json!("gpu-next")),("container-fps".into(),json!(24.0)),("video-format".into(),json!("h264")),
  ("video-dec-params".into(),input.clone()),("video-params".into(),input),("video-out-params".into(),output),("vf".into(),json!([{"name":"vapoursynth","enabled":true,"params":{"file":name,"user-data":"biro-color-v1-1-1"}}]))]);
  (b,p)
 }
 #[test]fn artcnn_bound_requires_the_exact_model_x2_sdr_range_and_siting(){
  let (b,p)=sample();assert!(b.valid(&p));
  let mut missing=p.clone();missing.remove("video-format");assert!(!b.valid(&missing));
  for codec in [Value::Null,json!("hevc"),json!("av1"),json!("vp9"),json!("unknown")]{
   let mut q=p.clone();q.insert("video-format".into(),codec);assert!(!b.valid(&q));
  }
  for (k,v) in [("w",json!(1280)),("gamma",json!("pq")),("colorlevels",json!("full")),("chroma-location",json!("left")),("pixelformat",json!("yuv444p"))]{
   let mut q=p.clone();q.get_mut("video-out-params").unwrap()[k]=v;assert!(!b.valid(&q),"{k}");
  }
  let mut q=p.clone();q.get_mut("vf").unwrap()[0]["params"]["file"]=json!("E:/owned/s/artcnn_dml_c4f32.vpy");assert!(!b.valid(&q));
  let mut nv=p.clone();nv.get_mut("video-dec-params").unwrap()["pixelformat"]=json!("nv12");assert!(b.valid(&nv));
  for bad in ["nv21","p010le","yuv420p10le","p016le","yuv422p","yuv444p","rgb24","unknown"]{
   let mut z=nv.clone();z.get_mut("video-out-params").unwrap()["pixelformat"]=json!(bad);assert!(!b.valid(&z),"{bad}");
  }
  let mut z=nv.clone();z.get_mut("video-dec-params").unwrap()["pixelformat"]=json!("d3d11");assert!(!b.valid(&z));
  z.get_mut("video-dec-params").unwrap()["hw-pixelformat"]=json!("nv12");assert!(b.valid(&z));
  let mut q=p.clone();q.insert("container-fps".into(),json!(60));assert!(!b.valid(&q));
  let mut q=p.clone();q.insert("path".into(),json!("other-source"));assert!(!b.valid(&q));
  let mut q=p.clone();for key in ["video-dec-params","video-params"]{q.get_mut(key).unwrap()["w"]=json!(640);}assert!(signal(&q,&b.path).is_none(),"no enlargement of Stage12 other model guards");
 }
}

#[cfg(test)]mod artcnn_relaunch_signal_tests{
 use super::*;
 #[test]fn artcnn_relaunch_rejects_incomplete_or_changed_source_signals(){
  let path="http://127.0.0.1:1/api/media/owned";
  let v=json!({"w":320,"h":180,"pixelformat":"d3d11","hw-pixelformat":"nv12","chroma-location":"mpeg2/4/h264","primaries":"bt.709","colormatrix":"bt.709","colorlevels":"limited","gamma":"bt.1886"});
  let p=Props::from([("path".into(),json!(path)),("vo-configured".into(),json!(true)),("current-vo".into(),json!("gpu-next")),("video-dec-params".into(),v.clone()),("video-params".into(),v.clone()),("video-out-params".into(),v),("container-fps".into(),json!(24.0)),("video-format".into(),json!("h264"))]);
  assert_eq!(art_relaunch_signal(&p,path),Some((320,180)));
  for key in ["video-dec-params","video-params"]{for(k,value)in [("w",json!(640)),("h",json!(1080)),("chroma-location",Value::Null),("chroma-location",json!("center")),("colormatrix",json!("bt.2020")),("gamma",json!("pq")),("gamma",json!("hlg")),("colorlevels",json!("full")),("hw-pixelformat",json!("p010")),("pixelformat",json!("nv21"))]{
   let mut v=p.clone();v.get_mut(key).unwrap()[k]=value;assert_eq!(art_relaunch_signal(&v,path),None);
  }}
  for fps in [Value::Null,json!(25.0),json!(60.0)]{let mut v=p.clone();v.insert("container-fps".into(),fps);assert_eq!(art_relaunch_signal(&v,path),None);}
  for codec in [Value::Null,json!("hevc"),json!("av1"),json!("vp9"),json!("unknown")]{let mut v=p.clone();v.insert("video-format".into(),codec);assert!(art_relaunch_signal(&v,path).is_none());}
  for (k,value) in [("gamma",json!("pq")),("colorlevels",json!("full")),("pixelformat",json!("yuv420p10le")),("chroma-location",Value::Null),("w",json!(1920))]{let mut v=p.clone();v.get_mut("video-out-params").unwrap()[k]=value;assert!(art_relaunch_signal(&v,path).is_none());}
  let mut enhanced=p.clone();enhanced.get_mut("video-out-params").unwrap()["w"]=json!(640);enhanced.get_mut("video-out-params").unwrap()["h"]=json!(360);enhanced.get_mut("video-out-params").unwrap()["pixelformat"]=json!("yuv420p");assert_eq!(art_relaunch_signal(&enhanced,path),Some((320,180)));
  let mut unknown=p.clone();unknown.remove("video-out-params");assert!(art_relaunch_signal(&unknown,path).is_none());
  assert!(art_relaunch_signal(&p,"other-media").is_none());
 }
}
