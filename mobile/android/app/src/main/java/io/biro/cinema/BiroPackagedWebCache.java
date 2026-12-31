package io.biro.cinema;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.RandomAccessFile;
import java.security.MessageDigest;
import java.nio.charset.StandardCharsets;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.FileVisitResult;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.SimpleFileVisitor;
import java.nio.file.StandardCopyOption;
import java.nio.file.attribute.BasicFileAttributes;

/** Transactional cache of this APK's generated UI assets only. Never takes a
 * user/library path and never touches biro_data or another application's files. */
final class BiroPackagedWebCache {
    private static final String WEB = "biro_web";
    private static final String STAGE = "biro_web_stage";
    private static final String PREVIOUS = "biro_web_previous";
    private static final String MARKER = ".biro_ver";
    // Exact startup/feature module closure of index.html (+ direct CSS and
    // the bundled HLS script). Keep in sync with the source dependency test;
    // excluding one hard import can leave an apparently valid but black UI.
    private static final String[] REQUIRED = {
        "index.html", "app.js", "app-constants.js", "styles.css",
        "mobile.css", "mobile-ui.js", "platform-runtime.js",
        "search-suggest-ui.js", "search-suggest-ui.css", "migration-ui.js",
        "onboarding-guide-ui.js", "onboarding-guide-ui.css",
        "updater-ui.js", "player-webgl.js", "ai-short-drama-ui.js",
        "authorized-hls-time-map.js", "context-menu-ui.js", "decode-arbiter.js", "gpu-frame-scheduler.js",
        "host-bridge.js", "hub-ui.css", "hub-ui.js", "migration-controller.js",
        "playback-session.js", "player-advanced-mode-contract.js", "player-aspect.js",
        "player-audio.js", "player-danmaku.js", "player-episode-groups.js",
        "player-extras.js", "player-loading-ui.js", "player-neural-sr.js",
        "player-purify-compat-route.js",
        "player-runtime-ui.css", "player-runtime-ui.js", "player-webcodecs.js",
        "qr-code-svg.js", "search-suggest-index.js", "source-evidence-ui.js", "vendor/hls.min.js",
        "web-static-api.js"
    };

    @FunctionalInterface
    interface StageWriter {
        void write(File stagedWeb) throws Exception;
    }

    @FunctionalInterface
    interface PackagedAssetReader {
        InputStream open(String criticalName) throws Exception;
    }

    private BiroPackagedWebCache() {}

    static String markerForApk(String assetVersion, long lastUpdateTime) throws IOException {
        if (assetVersion == null || !assetVersion.matches("[A-Za-z0-9._-]{1,80}") || lastUpdateTime <= 0) {
            throw new IOException("invalid packaged web cache identity");
        }
        return assetVersion + "@apk:" + lastUpdateTime;
    }

    private static File directCacheChild(File parent, String name) throws IOException {
        File f = new File(parent, name);
        // Canonical verification also rejects symlinked generated cache roots;
        // the only possible mutable roots are the three fixed private names.
        if (!f.getCanonicalFile().equals(f.getAbsoluteFile())
                || !parent.equals(f.getParentFile())) {
            throw new IOException("unsafe packaged web cache path");
        }
        return f;
    }

    private static boolean requiredFilesReady(File web) throws IOException {
        if (!web.isDirectory() || Files.isSymbolicLink(web.toPath())) return false;
        for (String name : REQUIRED) {
            File f = new File(web, name);
            // Nested critical paths (e.g. vendor/hls.min.js) must be inside
            // this generated cache. Canonical comparison rejects a symlinked
            // parent even when the final file itself is not a symlink.
            if (!f.isFile() || f.length() == 0 || Files.isSymbolicLink(f.toPath())
                    || !f.getCanonicalFile().equals(f.getAbsoluteFile())) return false;
        }
        return true;
    }

    private static boolean matches(File web, String expectedMarker) throws Exception {
        if (!requiredFilesReady(web)) return false;
        File marker = new File(web, MARKER);
        if (!marker.isFile() || marker.length() <= 0 || marker.length() > 4096
                || Files.isSymbolicLink(marker.toPath())) return false;
        String[] lines = new String(Files.readAllBytes(marker.toPath()), StandardCharsets.UTF_8).split("\\n", -1);
        if (lines.length != REQUIRED.length + 1 || !expectedMarker.equals(lines[0])) return false;
        // The marker is app-private, written only after comparing these
        // same critical files byte-for-byte to the installed APK. On launch,
        // hash only this bounded set of cached files (not the APK, media,
        // or rest of the web tree), on the startup background executor.
        // Length-only markers from earlier builds cannot bless changed bytes.
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        byte[] buffer = new byte[32 * 1024];
        for (int i = 0; i < REQUIRED.length; i++) {
            String name = REQUIRED[i];
            File file = new File(web, name);
            String prefix = name + ":" + file.length() + ":";
            String entry = lines[i + 1];
            if (!entry.startsWith(prefix) || entry.length() != prefix.length() + 64) return false;
            String expected = entry.substring(prefix.length());
            try (InputStream cached = Files.newInputStream(file.toPath())) {
                // Equality to canonical lowercase hex rejects malformed digests
                // as well as byte corruption, without one regex per file.
                if (!expected.equals(hex(sha256(cached, digest, buffer)))) return false;
            }
        }
        return true;
    }

    private static void removeGeneratedTree(File parent, File path) throws IOException {
        // Revalidate before any recursive operation. walkFileTree does not
        // follow symlink children, so a generated link is only deleted itself.
        File checked = directCacheChild(parent, path.getName());
        if (!checked.equals(path) || !(WEB.equals(path.getName())
                || STAGE.equals(path.getName()) || PREVIOUS.equals(path.getName()))) {
            throw new IOException("not a generated cache directory");
        }
        if (!Files.exists(path.toPath(), java.nio.file.LinkOption.NOFOLLOW_LINKS)) return;
        Files.walkFileTree(path.toPath(), new SimpleFileVisitor<Path>() {
            @Override public FileVisitResult visitFile(Path file, BasicFileAttributes attrs) throws IOException {
                Files.delete(file);
                return FileVisitResult.CONTINUE;
            }
            @Override public FileVisitResult postVisitDirectory(Path dir, IOException error) throws IOException {
                if (error != null) throw error;
                Files.delete(dir);
                return FileVisitResult.CONTINUE;
            }
        });
    }

    private static void renameSibling(File parent, File from, File to) throws IOException {
        if (!directCacheChild(parent, from.getName()).equals(from)
                || !directCacheChild(parent, to.getName()).equals(to)
                || !from.isDirectory() || to.exists()) {
            throw new IOException("invalid generated cache promotion");
        }
        try {
            Files.move(from.toPath(), to.toPath(), StandardCopyOption.ATOMIC_MOVE);
        } catch (AtomicMoveNotSupportedException unavailable) {
            // Same app-private parent/volume: use a directory rename, never
            // copy into the live path while a WebView could read partial bytes.
            if (!from.renameTo(to)) throw new IOException("generated cache rename failed", unavailable);
        }
    }

    private static byte[] sha256(InputStream input, MessageDigest digest, byte[] buf) throws IOException {
        digest.reset();
        int n;
        while ((n = input.read(buf)) != -1) {
            if (n > 0) digest.update(buf, 0, n);
        }
        return digest.digest();
    }

    private static String hex(byte[] bytes) {
        final char[] digits = "0123456789abcdef".toCharArray();
        char[] result = new char[bytes.length * 2];
        for (int i = 0; i < bytes.length; i++) {
            int value = bytes[i] & 0xff;
            result[i * 2] = digits[value >>> 4];
            result[i * 2 + 1] = digits[value & 0x0f];
        }
        return new String(result);
    }

    /** Verify actual packaged critical bytes once on extraction, and flush
     * the verified files before committing the small completeness marker. */
    private static String verifyPackagedCriticalFiles(File stage, String marker, PackagedAssetReader assets) throws Exception {
        StringBuilder complete = new StringBuilder(marker);
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        byte[] buffer = new byte[32 * 1024];
        for (String name : REQUIRED) {
            File f = new File(stage, name);
            byte[] expected;
            byte[] actual;
            try (InputStream bundled = assets.open(name); InputStream copied = Files.newInputStream(f.toPath())) {
                expected = sha256(bundled, digest, buffer);
                actual = sha256(copied, digest, buffer);
            }
            if (!MessageDigest.isEqual(expected, actual)) throw new IOException("packaged web critical bytes mismatch");
            try (RandomAccessFile fd = new RandomAccessFile(f, "rw")) { fd.getFD().sync(); }
            complete.append('\n').append(name).append(':').append(f.length()).append(':').append(hex(expected));
        }
        return complete.toString();
    }

    private static void writeMarker(File stage, String marker) throws IOException {
        File f = new File(stage, MARKER);
        if (f.exists() || Files.isSymbolicLink(f.toPath())) throw new IOException("unexpected packaged marker");
        try (FileOutputStream out = new FileOutputStream(f)) {
            out.write(marker.getBytes(StandardCharsets.UTF_8));
            out.getFD().sync();
        }
    }

    /** Returns true only when a complete new web bundle was promoted.
     * Synchronized to protect two Activity starts within the same process.
     * Caller invokes off the UI thread. */
    static synchronized boolean ensure(File filesDir, String marker, StageWriter writer, PackagedAssetReader assets) throws Exception {
        File parent = filesDir.getCanonicalFile();
        if (!parent.isDirectory() || marker == null || marker.length() > 128
                || !marker.matches("[A-Za-z0-9._-]{1,80}@apk:[0-9]{1,20}")) {
            throw new IOException("invalid generated cache args");
        }
        File web = directCacheChild(parent, WEB);
        File stage = directCacheChild(parent, STAGE);
        File previous = directCacheChild(parent, PREVIOUS);

        // Crash between the two directory renames: recover the last complete
        // generated web tree before attempting any new extraction.
        if (!requiredFilesReady(web) && requiredFilesReady(previous)) {
            if (web.exists()) removeGeneratedTree(parent, web);
            renameSibling(parent, previous, web);
        }
        if (matches(web, marker)) {
            if (stage.exists()) removeGeneratedTree(parent, stage);
            if (previous.exists()) removeGeneratedTree(parent, previous);
            return false;
        }
        if (stage.exists()) removeGeneratedTree(parent, stage);
        if (!stage.mkdir()) throw new IOException("cannot prepare generated web stage");
        boolean promoted = false;
        try {
            writer.write(stage);
            if (!requiredFilesReady(stage)) throw new IOException("incomplete packaged web assets");
            writeMarker(stage, verifyPackagedCriticalFiles(stage, marker, assets));
            if (!matches(stage, marker)) throw new IOException("invalid generated web stage");
            if (previous.exists()) removeGeneratedTree(parent, previous);
            if (web.exists()) renameSibling(parent, web, previous);
            try {
                renameSibling(parent, stage, web);
                if (!matches(web, marker)) throw new IOException("promoted web assets incomplete");
                promoted = true;
            } catch (Exception failure) {
                // Restore the last complete prior cache. Never expose a
                // partly copied new bundle or write its marker into old bytes.
                if (web.exists()) removeGeneratedTree(parent, web);
                if (previous.exists()) renameSibling(parent, previous, web);
                throw failure;
            }
        } finally {
            if (!promoted && stage.exists()) {
                try { removeGeneratedTree(parent, stage); }
                catch (IOException ignored) { /* next launch will retry this generated cache */ }
            }
        }
        if (previous.exists()) removeGeneratedTree(parent, previous);
        return true;
    }
}
