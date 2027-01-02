"""Validate CI input against SOURCE version and audited dependency lock (no external requests)."""
import pathlib,re,sys,tomllib
root=pathlib.Path(__file__).resolve().parent.parent
version=sys.argv[1] if len(sys.argv)>1 else ""
if not re.fullmatch(r"\d+\.\d+\.\d+",version): raise SystemExit("Invalid semantic build version")
major,minor,patch=map(int,version.split("."))
# Historical project scheme v1.0.15 -> 11500, v1.0.16 -> 11600.
if not (0<=minor<=9 and 0<=patch<=99): raise SystemExit("Version outside current versionCode scheme")
version_code=str(major*10000+minor*1000+patch*100)
workspace=tomllib.loads((root/"Cargo.toml").read_text("utf-8"))
assert workspace["workspace"]["package"]["version"]==version,"Cargo version mismatch"
names=set(workspace["workspace"]["members"])
names={pathlib.PurePosixPath(x).name for x in names}
lock=tomllib.loads((root/"Cargo.lock").read_text("utf-8"))
packages=lock["package"]
for p in packages:
    source=p.get("source","")
    if source and source!="registry+https://github.com/rust-lang/crates.io-index":
        raise SystemExit("Unapproved dependency source in Cargo.lock")
    if p["name"] in names and not source:
        assert p["version"]==version,f"workspace lock mismatch: {p['name']}"
gradle=(root/"mobile/android/app/build.gradle.kts").read_text("utf-8")
assert f'versionName = "{version}"' in gradle,"Android version mismatch"
assert f'versionCode = {version_code}' in gradle,"Android code mismatch"
ios=(root/"mobile/ios/project.yml").read_text("utf-8")
for key in ("CFBundleShortVersionString","MARKETING_VERSION"):
    assert f'{key}: "{version}"' in ios,"iOS marketing version mismatch"
for key in ("CFBundleVersion","CURRENT_PROJECT_VERSION"):
    assert f'{key}: "{version_code}"' in ios,"iOS build version mismatch"
web=(root/"apps/cinema_web/updater-ui.js").read_text("utf-8")
assert f"current_version: '{version}'" in web,"Web version mismatch"
static_web=(root/"apps/cinema_web/web-static-api.js").read_text("utf-8")
assert f"version: '{version}'" in static_web,"Static web fallback version mismatch"
print(f"Verified source/build versions {version} ({version_code}), workspace lock has only public crates.io and local workspace sources.")
