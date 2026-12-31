import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';

const appJs = fs.readFileSync(path.resolve('apps/cinema_web/app.js'), 'utf8');
const hubJs = fs.readFileSync(path.resolve('apps/cinema_web/hub-ui.js'), 'utf8');

test('getUnifiedEpisodeStreams allows manual 4K hub selection on both movies and episodic series while guarding unverified auto-play', () => {
  const fnMatch = appJs.match(/function getUnifiedEpisodeStreams\(detail, episodeIdx=0\) \{[\s\S]*?\n\}/);
  assert.ok(fnMatch, 'getUnifiedEpisodeStreams must exist');
  const getUnifiedEpisodeStreams = new Function(
    'isAiShortItem',
    'isAiShortId',
    'rankAndDedupeStreams',
    `return (${fnMatch[0]});`
  )(
    (item) => Boolean(item?._isAiShort),
    (id) => String(id || '').startsWith('aishort:'),
    (list) => list
  );

  const pansouLine = {
    id: 'hub:pansou:quark:0',
    label: '✦ 夸克网盘 #1 · 4K HDR',
    url: 'biro-hub://pansou?provider=quark&share_url=https%3A%2F%2Fpan.quark.cn%2Fs%2Fabc12345',
    source_kind: 'pansou',
  };
  const magnetLine = {
    id: 'hub:magnet:0',
    label: '✦ 磁力 #1 · 4K Remux',
    url: 'biro-hub://magnet?magnet=magnet%3A%3Fxt%3Durn%3Abtih%3A0123456789abcdef0123456789abcdef01234567',
    source_kind: 'magnet',
  };
  const vodLine = {
    id: 'vod:ikun:ep1',
    label: '爱坤高清',
    url: 'https://cdn.example/ep1.m3u8',
    source_kind: 'vod',
  };

  // Unverified automatic playback does NOT auto-substitute PanSou/Magnet lines
  const autoSeries = getUnifiedEpisodeStreams(
    {
      item: { id: 'vod:series:庆余年:y2024', kind: 'series' },
      episodes: [{ id: 'ep1', episode: 1, streams: [vodLine] }],
      streams: [],
      _hubStreams: [pansouLine, magnetLine],
    },
    0
  );
  assert.deepEqual(autoSeries.map((s) => s.id), ['vod:ikun:ep1']);

  // Explicit manual 4K hub selection retains ALL 4K hub lines even on episodic series
  const manualSeries = getUnifiedEpisodeStreams(
    {
      item: { id: 'vod:series:庆余年:y2024', kind: 'series' },
      episodes: [{ id: 'ep1', episode: 1, streams: [vodLine] }],
      streams: [],
      _manualHubSelection: true,
      _hubStreams: [pansouLine, magnetLine],
    },
    0
  );
  assert.deepEqual(manualSeries.map((s) => s.id), ['hub:pansou:quark:0', 'hub:magnet:0', 'vod:ikun:ep1']);

  // Exact AI Short items remain strictly isolated from Hub streams
  const aiShort = getUnifiedEpisodeStreams(
    {
      item: { id: 'aishort:1', kind: 'series', _isAiShort: true },
      episodes: [{ id: 'ep1', episode: 1, streams: [vodLine] }],
      streams: [],
      _manualHubSelection: true,
      _hubStreams: [pansouLine, magnetLine],
    },
    0
  );
  assert.deepEqual(aiShort.map((s) => s.id), ['vod:ikun:ep1']);
});

test('detail page, player line menu, and progressive cloud search wire all 4K Hub channels and adequate timeouts', () => {
  // Detail page merges pansou + magnet biro-hub:// URLs into the single unified line bar (no duplicate hub panel)
  assert.match(appJs, /biro-hub:\\\/\\\/\(pansou\|magnet\)/);
  assert.match(appJs, /\/api\/detail\/hub\?/);
  assert.doesNotMatch(appJs, /detailHubCandidatesPanel/);
  assert.match(appJs, /id="detailCopyLineBtn"/);

  // Player quality menu exposes candidate 4K hub lines for 1-click switching
  assert.match(appJs, /data-pick-hub-stream/);

  // Timeouts are no longer inverted against slow cold PanSou & cloud temp-transfer backends
  assert.match(appJs, /\/api\/hub\/pansou\/search[\s\S]{0,120}timeoutMs:\s*26500/);
  assert.match(appJs, /\/api\/hub\/pansou\/resolve[\s\S]{0,1200}timeoutMs:\s*30000/);
});

test('hub-ui exposes PanSou API Token, fixes pending_temp_count, and enables recursive remote mount scan by default', () => {
  assert.match(hubJs, /hubPanSouToken/);
  assert.match(hubJs, /clear_api_token/);
  assert.match(hubJs, /pending_temp_count\s*\?\?\s*hub\.pansou\?\.active_temp_count/);
  assert.match(hubJs, /id="srcRemoteRecursive"\s+checked/);
  assert.match(hubJs, /\/api\/hub\/pansou\/search[\s\S]{0,180}timeoutMs:\s*28000/);
});
