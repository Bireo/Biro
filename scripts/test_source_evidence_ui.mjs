import {test} from 'node:test';
import assert from 'node:assert/strict';
import {sourceHealthPresentation,sourceQualityEvidence,formatSourceQuality,classifyResourceEvidence} from '../apps/cinema_web/source-evidence-ui.js';

test('configured/unknown does not create current runtime evidence',()=>{
 const p=sourceHealthPresentation({status:'在线',last_latency_ms:12,metadata:{state:'unknown',latency_ms:12}});
 assert.equal(p.summary,'目录未测 · 播放未测');
 assert.equal(p.metadata.latency_ms,null);assert.doesNotMatch(p.detail,/12|在线/);
});
test('metadata, first-frame and disabled lanes remain independent',()=>{
 const raw={metadata:{state:'ready',latency_ms:42},playback:{state:'degraded',latency_ms:11}};
 let p=sourceHealthPresentation(raw);assert.equal(p.summary,'目录正常 · 播放不稳');assert.equal(p.metadata.latencyText,'42 ms');assert.equal(p.playback.latency_ms,null);
 p=sourceHealthPresentation({metadata:{state:'cooldown'},playback:{state:'ready',latency_ms:0}});
 assert.equal(p.summary,'目录暂缓 · 已观察首帧');assert.match(p.detail,/首帧 0 ms/);
 p=sourceHealthPresentation(raw,false);assert.equal(p.summary,'已停用');assert.equal(p.metadata.latency_ms,null);
});
test('only explicit source declaration or current decoded dims changes quality label',()=>{
 for(const quality of ['HD','1080P','4K','超清','原盘','清晰度未验证','4K（来源标称） extra','']){
  assert.equal(formatSourceQuality({label:'4K HDR 某源',quality,specs:['4K']}),'未验证');
 }
 assert.equal(formatSourceQuality({quality:'4K（来源标称）'}),'标称4K');
 assert.equal(formatSourceQuality({quality:'HD(来源标称)'}),'标称HD');
 assert.equal(formatSourceQuality({quality:'1080P（来源标称）'},{width:360,height:640}),'360×640');
 assert.equal(sourceQualityEvidence('标称1080P',{width:360,height:640}).hd,false);
 assert.equal(sourceQualityEvidence('标称1080P',{width:1080,height:1920}).hd,true);
});
test('catalog quality and completion remain separate dimensions',()=>{
 const c=(runtime,extras={})=>classifyResourceEvidence({runtime,...extras});
 for(const val of ['HD','1080P','4K','正片','已更新至第12集','共 12 集','未完结','12分钟','高清影片']){
  assert.equal(c(val).isCompleted,false,val);
 }
 for(const val of ['完结','已完结','全集','全12集','第12集完结']){assert.equal(c(val).isCompleted,true,val);assert.equal(c(val).isHdClean,false,val);}
 assert.equal(c('4K').isHdClean,true);assert.equal(c('1080P').isHdClean,true);
 assert.equal(c('正片',{badges:['1080P 高清']}).isHdClean,false);
 assert.equal(c('共 12 集',{badges:['HD（来源标称）']}).isHdClean,true);
 assert.equal(c('枪版',{badges:['4K（来源标称）']}).isHdClean,false);
 assert.equal(c('全12集',{badges:['4K（来源标称）']}).isHdClean,true);
 assert.equal(c('正片',{title:'4K 超清完结',source_label:'在线极速'}).isHdClean,false);
});
