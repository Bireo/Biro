import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import test from 'node:test';
const swift=await readFile(new URL('../mobile/ios/BiroApp/LiquidGlass.swift',import.meta.url),'utf8');
const root=await readFile(new URL('../mobile/ios/BiroApp/BiroApp.swift',import.meta.url),'utf8');
const bridge=await readFile(new URL('../mobile/ios/BiroApp/BiroWebView.swift',import.meta.url),'utf8');
const phone=swift.split('struct BiroLiquidGlassTabBar')[1];
const ipad=swift.split('struct BiroIpadBottomGlassDock: View')[1]?.split('struct BiroJellyButtonStyle')[0];
assert.ok(ipad, 'native iPad bottom dock implementation is required');
test('iPhone six first-level destinations preserve the previous five order and route',()=>{
 const items=phone.match(/private let items[^=]+=\s*\[([\s\S]*?)\n    \]/)?.[1];assert.ok(items);
 assert.deepEqual([...items.matchAll(/\("([^"]+)",/g)].map(m=>m[1]),['home','all','ai_short_drama','calendar','library','profile']);
 assert.match(root,/BiroWebView\(url: url, isIpad: isIpad, bridgeState: bridgeState\)/);
 assert.doesNotMatch(root,/BiroNativeLiquidTabShell\(/);
 assert.match(root,/if bridgeState.serverUrl != nil && showNativeTabBar/);
 assert.match(bridge,/let nativeTabBar = !isIpad/);
 assert.match(phone,/onSelect\(items\[idx\]\.key\)/);
 assert.match(phone,/accessibilityAddTraits\(selected \? \.isSelected : \[\]\)/);
});
test('six-button capsule remains at least 44pt per tap target on a 320pt phone',()=>{
 const max=Number(phone.match(/\.frame\(maxWidth: ([0-9]+), maxHeight: 58\)/)[1]);
 const outer=Number(phone.match(/\.padding\(\.horizontal, ([0-9]+)\)\s*\n\s*\}/)[1]);
 const inset=Number(phone.match(/let inset: CGFloat = ([0-9]+)/)[1]);
 assert.ok((Math.min(max,320-2*outer)-2*inset)/6>=44);
});
test('native iPad bottom dock preserves all routes, compact scroll and accessible selection',()=>{
 const items=ipad.match(/private let items[^=]+=\s*\[([\s\S]*?)\n    \]/)?.[1];assert.ok(items);
 assert.deepEqual([...items.matchAll(/\("([^"]+)",/g)].map(m=>m[1]),['home','all','ai_short_drama','movie','series','anime','variety','calendar','library']);
 assert.match(root,/if bridgeState\.serverUrl != nil && showNativeIpadNav\s*\{\s*BiroIpadBottomGlassDock\(/);
 assert.match(ipad,/let minItem = max\(44, min\(88, minimumItemWidth\)\)/);
 assert.match(ipad,/if narrow \{\s*ScrollViewReader[\s\S]+?ScrollView\(\.horizontal, showsIndicators: false\)/);
 assert.match(ipad,/accessibilityLabel\(item\.title\)/);
 assert.match(ipad,/accessibilityAddTraits\(restingIndex == index \? \.isSelected : \[\]\)/);
 assert.match(ipad,/if key != activeView \{ onSelect\(key\) \}/);
});
