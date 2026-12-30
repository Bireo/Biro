import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';

const swift = await readFile(new URL('../mobile/ios/BiroApp/LiquidGlass.swift', import.meta.url), 'utf8');
const root = await readFile(new URL('../mobile/ios/BiroApp/BiroApp.swift', import.meta.url), 'utf8');
const bridge = await readFile(new URL('../mobile/ios/BiroApp/BiroWebView.swift', import.meta.url), 'utf8');
const css = await readFile(new URL('../apps/cinema_web/mobile.css', import.meta.url), 'utf8');
const mobileUi = await readFile(new URL('../apps/cinema_web/mobile-ui.js', import.meta.url), 'utf8');
const html = await readFile(new URL('../apps/cinema_web/index.html', import.meta.url), 'utf8');

const shell = swift.split('struct BiroNativeLiquidTabShell')[1]?.split('struct BiroIpadBottomGlassDock')[0];
const ipad = swift.split('struct BiroIpadBottomGlassDock: View')[1];
assert.ok(shell, 'native UITabBarController shell implementation is required');
assert.ok(ipad, 'native iPadOS < 26 bottom dock implementation is required');

test('iPhone uses genuine 5-tab native UITabBarController (Plan B) with zero More overflow and keyboard safety', () => {
  const phoneItems = shell.match(/static let phoneTabs[^=]+=\s*\[([\s\S]*?)\n    \]/)?.[1];
  assert.ok(phoneItems);
  assert.deepEqual(
    [...phoneItems.matchAll(/\("([^"]+)",/g)].map((m) => m[1]),
    ['home', 'all', 'ai_short_drama', 'library', 'profile'],
  );
  assert.match(root, /BiroNativeLiquidTabShell\(/);
  assert.match(root, /!keyboardVisible/);
  assert.match(root, /!bridgeState\.pipActive/);
  assert.match(root, /\.ignoresSafeArea\(\.keyboard,\s*edges:\s*\.bottom\)/);
  assert.match(bridge, /let nativeTabBar = !isIpad/);
  assert.match(bridge, /final class BiroOptimizedWebView: WKWebView/);
  assert.match(bridge, /override var inputAccessoryView: UIView\?/);
  assert.doesNotMatch(swift, /Color\.clear[\s\S]{0,160}\.glassEffect\(/);
});

test('iPadOS 26+ uses native Liquid Glass UITabBarController while iPadOS < 26 retains fixed bottom Dock', () => {
  const ipadShellItems = shell.match(/static let ipadTabs[^=]+=\s*\[([\s\S]*?)\n    \]/)?.[1];
  assert.ok(ipadShellItems);
  assert.deepEqual(
    [...ipadShellItems.matchAll(/\("([^"]+)",/g)].map((m) => m[1]),
    ['home', 'all', 'ai_short_drama', 'movie', 'series', 'anime', 'variety', 'calendar', 'library'],
  );
  const ipadDockItems = ipad.match(/private let items[^=]+=\s*\[([\s\S]*?)\n    \]/)?.[1];
  assert.ok(ipadDockItems);
  assert.deepEqual(
    [...ipadDockItems.matchAll(/\("([^"]+)",/g)].map((m) => m[1]),
    ['home', 'all', 'ai_short_drama', 'movie', 'series', 'anime', 'variety', 'calendar', 'library'],
  );
  assert.match(root, /private var useNativeTabShell: Bool \{\s*!isIpad \|\| isLiquidGlassOS\s*\}/);
  assert.match(root, /if bridgeState\.serverUrl != nil && showNativeIpadBottomDock \{\s*BiroIpadBottomGlassDock\(/);
  assert.match(ipad, /let minItem = max\(44, min\(88, minimumItemWidth\)\)/);
  assert.match(ipad, /if narrow \{\s*ScrollViewReader[\s\S]+?ScrollView\(\.horizontal, showsIndicators: false\)/);
  assert.match(ipad, /accessibilityLabel\(item\.title\)/);
  assert.match(ipad, /accessibilityAddTraits\(restingIndex == index \? \.isSelected : \[\]\)/);
  assert.match(ipad, /if key != activeView \{ onSelect\(key\) \}/);
});

test('mobile Web UI eliminates CSS backdrop-filter blur and keeps 5-tab fallback aligned with Plan B', () => {
  assert.doesNotMatch(css, /backdrop-filter:\s*blur\(/);
  const tabMatch = mobileUi.match(/const TAB_ORDER = \[([^\]]+)\]/);
  assert.ok(tabMatch);
  assert.deepEqual(
    [...tabMatch[1].matchAll(/'([^']+)'/g)].map((m) => m[1]),
    ['home', 'all', 'ai_short_drama', 'library', 'profile'],
  );
  const htmlTabs = [...html.matchAll(/data-mtab="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(htmlTabs, ['home', 'all', 'ai_short_drama', 'library', 'profile']);
  assert.doesNotMatch(mobileUi, /mobileAdvancedModeHtml\(\)/);
  assert.doesNotMatch(mobileUi, /data-m-open-purify="1"/);
});
