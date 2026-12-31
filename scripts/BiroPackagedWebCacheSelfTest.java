package io.biro.cinema;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicInteger;
public class BiroPackagedWebCacheSelfTest {
    static final String[] REQUIRED = {"index.html","app.js","app-constants.js","styles.css","mobile.css","mobile-ui.js","platform-runtime.js","search-suggest-ui.js","search-suggest-ui.css","migration-ui.js","onboarding-guide-ui.js","onboarding-guide-ui.css","updater-ui.js","player-webgl.js","ai-short-drama-ui.js","authorized-hls-time-map.js","context-menu-ui.js","decode-arbiter.js","gpu-frame-scheduler.js","host-bridge.js","hub-ui.css","hub-ui.js","migration-controller.js","playback-session.js","player-advanced-mode-contract.js","player-aspect.js","player-audio.js","player-danmaku.js","player-episode-groups.js","player-extras.js","player-loading-ui.js","player-neural-sr.js","player-purify-compat-route.js","player-runtime-ui.css","player-runtime-ui.js","player-webcodecs.js","qr-code-svg.js","search-suggest-index.js","source-evidence-ui.js","vendor/hls.min.js","web-static-api.js"};
    static int pass;
    static AtomicInteger copies=new AtomicInteger();
    static byte[] payload(String release,String name){return ("owned-synthetic-web:"+release+":"+name).getBytes(StandardCharsets.UTF_8);}
    static BiroPackagedWebCache.PackagedAssetReader reader(String release){return name->new ByteArrayInputStream(payload(release,name));}
    static BiroPackagedWebCache.StageWriter writer(String release){
        return stage->{copies.incrementAndGet();for(String name:REQUIRED){Path f=stage.toPath().resolve(name);Files.createDirectories(f.getParent());Files.write(f,payload(release,name));}};
    }
    static void check(String label,boolean okay){if(!okay)throw new AssertionError(label);pass++;System.out.println("PASS "+label);}
    static String read(Path f)throws Exception{return new String(Files.readAllBytes(f),StandardCharsets.UTF_8);}
    static boolean all(Path web,String release)throws Exception{
        for(String name:REQUIRED)if(!java.util.Arrays.equals(Files.readAllBytes(web.resolve(name)),payload(release,name)))return false;
        return true;
    }
    static void expectFailure(Callable<?> action)throws Exception{try{action.call();throw new AssertionError("must reject invalid candidate");}catch(IOException expected){}}
    public static void main(String[] args)throws Exception{
        Path sandbox=Files.createTempDirectory(Path.of(args[0]),"actual-cache-fs-");
        Path files=sandbox.resolve("files");Files.createDirectory(files);
        Path data=files.resolve("biro_data");Files.createDirectory(data);
        Files.writeString(data.resolve("cinema.db"),"SYNTHETIC DB sentinel");
        Path legacy=sandbox.resolve("old-app");Files.createDirectory(legacy);Files.writeString(legacy.resolve("legacy.db"),"SYNTHETIC legacy sentinel");
        File root=files.toFile();Path web=files.resolve("biro_web"),stage=files.resolve("biro_web_stage"),prev=files.resolve("biro_web_previous");
        String m1=BiroPackagedWebCache.markerForApk("1.0.16-migration-r1",1000);
        String m2=BiroPackagedWebCache.markerForApk("1.0.16-migration-r1",2000);
        String m3=BiroPackagedWebCache.markerForApk("1.0.16-migration-r1",3000);
        check("APK same version different lastUpdateTime changes marker",!m1.equals(m2));
        check("first actual extraction and exact APK bytes",BiroPackagedWebCache.ensure(root,m1,writer("A"),reader("A"))&&all(web,"A")&&copies.get()==1&&read(web.resolve(".biro_ver")).startsWith(m1+"\n"));
        check("unchanged restart no stage or APK asset reader invocation",!BiroPackagedWebCache.ensure(root,m1,stageDir->{throw new AssertionError("unexpected copy");},name->{throw new AssertionError("unexpected hash");})&&copies.get()==1);
        check("same-version APK replacement refreshes exactly once",BiroPackagedWebCache.ensure(root,m2,writer("B"),reader("B"))&&all(web,"B")&&copies.get()==2&&!Files.exists(stage)&&!Files.exists(prev));
        expectFailure(()->BiroPackagedWebCache.ensure(root,m3,dir->{Files.writeString(dir.toPath().resolve("app.js"),"partial");throw new IOException("synthetic interrupted asset copy");},reader("C")));
        check("partial copy failure retains complete old web tree+marker",all(web,"B")&&read(web.resolve(".biro_ver")).startsWith(m2+"\n")&&!Files.exists(stage));
        expectFailure(()->BiroPackagedWebCache.ensure(root,m3,dir->Files.writeString(dir.toPath().resolve("app.js"),"nonempty partial"),reader("C")));
        check("missing critical files cannot promote",all(web,"B")&&!Files.exists(stage));
        expectFailure(()->BiroPackagedWebCache.ensure(root,m3,dir->{writer("C").write(dir);byte[] expected=payload("C","app.js");expected[0]^=1;Files.write(dir.toPath().resolve("app.js"),expected);},reader("C")));
        check("same-length wrong app.js rejected by staged APK SHA",all(web,"B")&&!Files.exists(stage));
        // Simulate interrupted process after old directory rename.
        Files.move(web,prev);Files.createDirectory(stage);Files.writeString(stage.resolve("app.js"),"interrupted stage");
        check("interrupted promotion restores previous tree without reextract",!BiroPackagedWebCache.ensure(root,m2,dir->{throw new AssertionError("unnecessary extraction");},name->{throw new AssertionError("unnecessary hashing");})&&all(web,"B")&&!Files.exists(prev)&&!Files.exists(stage));
        // Marker still matches first line but stored length detects truncation.
        Files.writeString(web.resolve("app.js"),"truncated");
        check("nonempty truncated critical file forces reextract",BiroPackagedWebCache.ensure(root,m2,writer("B"),reader("B"))&&all(web,"B"));
        // Warm cache is app-private, but same-length corruption after any
        // previous successful promotion must not bless stale JS with a good length.
        byte[] bad = Files.readAllBytes(web.resolve("app.js"));
        bad[0] ^= 1;
        Files.write(web.resolve("app.js"), bad);
        int beforeWarmRepair = copies.get();
        check("same-length warm app.js corruption forces one validated re-extraction",
                BiroPackagedWebCache.ensure(root,m2,writer("B"),reader("B")) && all(web,"B") && copies.get()==beforeWarmRepair+1);
        check("repair does not extract or open APK assets again next launch",
                !BiroPackagedWebCache.ensure(root,m2,dir->{throw new AssertionError("unexpected copy");},name->{throw new AssertionError("unexpected APK asset read");}));
        String fullMarker = read(web.resolve(".biro_ver"));
        String lengthOnly = fullMarker.replaceAll(":[0-9a-f]{64}(?=\\n|$)", "");
        Files.writeString(web.resolve(".biro_ver"),lengthOnly);
        check("legacy length-only marker cannot validate the critical cache",
                BiroPackagedWebCache.ensure(root,m2,writer("B"),reader("B")) && all(web,"B"));
        // Partial warm corruption never enables promotion of a failed stage.
        byte[] broken = Files.readAllBytes(web.resolve("platform-runtime.js"));
        broken[0] ^= 1;
        Files.write(web.resolve("platform-runtime.js"), broken);
        expectFailure(()->BiroPackagedWebCache.ensure(root,m2,dir->{throw new IOException("copy failed");},reader("B")));
        check("failed warm repair never creates a current-looking partial new cache",
                !Files.exists(stage) && Files.exists(web.resolve(".biro_ver")) && java.util.Arrays.equals(Files.readAllBytes(web.resolve("platform-runtime.js")),broken));
        check("later successful repair restores verified old-version bytes",
                BiroPackagedWebCache.ensure(root,m2,writer("B"),reader("B")) && all(web,"B"));
        // Missing hard script/import cannot masquerade as complete on either
        // staged promotion or a previously validated warm cache.
        expectFailure(()->BiroPackagedWebCache.ensure(root,m3,dir->{writer("C").write(dir);Files.delete(dir.toPath().resolve("player-extras.js"));},reader("C")));
        check("staged omitted hard import rejected, old tree preserved",all(web,"B")&&!Files.exists(stage));
        Files.delete(web.resolve("player-extras.js"));
        check("warm missing player-extras.js forces validated extraction",BiroPackagedWebCache.ensure(root,m2,writer("B"),reader("B"))&&all(web,"B"));
        byte[] brokenMap=payload("B","authorized-hls-time-map.js");brokenMap[0]^=1;
        Files.write(web.resolve("authorized-hls-time-map.js"),brokenMap);
        check("warm same-length corrupted hard import forces extraction",BiroPackagedWebCache.ensure(root,m2,writer("B"),reader("B"))&&all(web,"B"));
        expectFailure(()->BiroPackagedWebCache.ensure(root,m3,dir->{writer("C").write(dir);byte[] malformed=payload("C","player-extras.js");malformed[0]^=1;Files.write(dir.toPath().resolve("player-extras.js"),malformed);},reader("C")));
        check("staged malformed same-length required import cannot promote",all(web,"B")&&!Files.exists(stage));
        Files.delete(web.resolve("vendor/hls.min.js"));
        check("warm missing nested HLS script forces extraction",BiroPackagedWebCache.ensure(root,m2,writer("B"),reader("B"))&&all(web,"B"));
        expectFailure(()->BiroPackagedWebCache.ensure(root,m3,dir->{writer("C").write(dir);Files.delete(dir.toPath().resolve("vendor/hls.min.js"));Files.delete(dir.toPath().resolve("vendor"));Files.writeString(dir.toPath().resolve("vendor"),"malformed parent");},reader("C")));
        check("staged invalid nested vendor directory cannot promote",all(web,"B")&&!Files.exists(stage));
        // Native compatibility is a hard static import even when the current
        // Android route is intentionally unavailable. A missing module still
        // prevents entire app bootstrap, so validate the exact packaged bytes.
        expectFailure(()->BiroPackagedWebCache.ensure(root,m3,dir->{writer("C").write(dir);Files.delete(dir.toPath().resolve("player-purify-compat-route.js"));},reader("C")));
        check("staged omitted compatibility import cannot publish",all(web,"B")&&!Files.exists(stage));
        Files.delete(web.resolve("player-purify-compat-route.js"));
        check("warm missing compatibility import forces verified extraction",BiroPackagedWebCache.ensure(root,m2,writer("B"),reader("B"))&&all(web,"B"));
        byte[] badCompat=payload("B","player-purify-compat-route.js");badCompat[0]^=1;
        Files.write(web.resolve("player-purify-compat-route.js"),badCompat);
        check("same-length corrupted compatibility import forces verified extraction",BiroPackagedWebCache.ensure(root,m2,writer("B"),reader("B"))&&all(web,"B"));
        check("healthy full closure next restart avoids APK reader and copy",!BiroPackagedWebCache.ensure(root,m2,dir->{throw new AssertionError("unexpected copy");},name->{throw new AssertionError("unexpected APK read");}));
        // Two simultaneous Activity starts, same APK update, one extraction.
        ExecutorService threads=Executors.newFixedThreadPool(2);
        int before=copies.get();Future<Boolean> a=threads.submit(()->BiroPackagedWebCache.ensure(root,m3,writer("C"),reader("C")));
        Future<Boolean> b=threads.submit(()->BiroPackagedWebCache.ensure(root,m3,writer("C"),reader("C")));
        check("concurrent startup copies once and never exposes mixed final versions",(a.get()^b.get())&&copies.get()==before+1&&all(web,"C"));
        threads.shutdownNow();
        expectFailure(()->BiroPackagedWebCache.markerForApk("bad",0));
        check("invalid APK marker rejected; user/legacy synthetic data unchanged",read(data.resolve("cinema.db")).equals("SYNTHETIC DB sentinel")&&read(legacy.resolve("legacy.db")).equals("SYNTHETIC legacy sentinel"));
        check("post-update restart does no extraction and no reader",!BiroPackagedWebCache.ensure(root,m3,dir->{throw new AssertionError("unexpected copy");},name->{throw new AssertionError("unexpected hash");}));
        if(args.length>1) {
            // Benchmark actual synchronized app web source bytes (not user media/data).
            Path source=Path.of(args[1]); Path perf=Files.createDirectory(sandbox.resolve("perf"));
            File perfRoot=perf.toFile();
            long bytes=0;for(String name:REQUIRED)bytes+=Files.size(source.resolve(name));
            BiroPackagedWebCache.ensure(perfRoot,m1,dir->{for(String name:REQUIRED){Path out=dir.toPath().resolve(name);Files.createDirectories(out.getParent());Files.copy(source.resolve(name),out);}},name->Files.newInputStream(source.resolve(name)));
            long[] warm=new long[30];
            for(int i=0;i<warm.length;i++) {
                long start=System.nanoTime();
                if(BiroPackagedWebCache.ensure(perfRoot,m1,dir->{throw new AssertionError("unexpected benchmark extract");},name->{throw new AssertionError("unexpected benchmark APK asset read");}))throw new AssertionError("unexpected benchmark extract");
                warm[i]=System.nanoTime()-start;
            }
            java.util.Arrays.sort(warm);
            check("30 warm starts using actual web source critical bytes, no APK read/copy",true);
            System.out.printf(java.util.Locale.ROOT,"WARM_BENCH bytes=%d trials=%d p50_ms=%.3f p95_ms=%.3f max_ms=%.3f (Java desktop, not Android device)%n",bytes,warm.length,warm[14]/1e6,warm[28]/1e6,warm[29]/1e6);
        }
        System.out.println("PASS_TOTAL "+pass+" (actual Java helper, disposable E filesystem; Android SDK/reinstall not run)");
    }
}
