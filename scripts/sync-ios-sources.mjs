#!/usr/bin/env node
// Sync iOS / iPadOS ESign (全能签) Dual-Route & AltStore / SideStore software sources
// directly from docs/update.json. Pure Node.js >= 18 ESM, zero external dependencies.

import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const ROOT_DIR = path.resolve(__dirname, '..');
const DOCS_DIR = path.join(ROOT_DIR, 'docs');
const UPDATE_JSON_PATH = path.join(DOCS_DIR, 'update.json');

const BASE_PAGES_URL = 'https://bireo.github.io/Biro';
const ICON_URL = `${BASE_PAGES_URL}/assets/biro-app-icon.png`;
const ESIGN_SOURCE_URL = `${BASE_PAGES_URL}/esign-source.json`;
const ESIGN_SOURCE_CN_URL = `${BASE_PAGES_URL}/esign-source-cn.json`;
const ALTSTORE_SOURCE_URL = `${BASE_PAGES_URL}/altstore-source.json`;
const DEFAULT_IOS_IPA_SIZE = 6776429;
const CN_PROXY_PREFIX = 'https://gh-proxy.com/';

function toIsoDate(raw) {
  const s = String(raw || '').trim();
  const match = s.match(/^(\d{4}-\d{2}-\d{2})/);
  if (match) return match[1];
  const parsed = Date.parse(s);
  if (Number.isFinite(parsed)) {
    return new Date(parsed).toISOString().slice(0, 10);
  }
  return new Date().toISOString().slice(0, 10);
}

function buildVersionDescription(notes, version) {
  const list = Array.isArray(notes)
    ? notes.map((line) => String(line || '').trim()).filter(Boolean)
    : [];
  if (!list.length) return `Biro v${version} 正式版更新。`;
  return list.map((line) => `• ${line}`).join('\n');
}

async function main() {
  const raw = await fs.readFile(UPDATE_JSON_PATH, 'utf8');
  const manifest = JSON.parse(raw);

  const version = String(manifest.version || '').trim();
  if (!/^\d+\.\d+\.\d+/.test(version)) {
    throw new Error(`Invalid version in docs/update.json: "${version}"`);
  }

  const versionDate = toIsoDate(manifest.released_at);
  const versionDescription = buildVersionDescription(manifest.notes, version);
  const iosMeta = manifest.platforms?.ios || {};
  const size = Number.isFinite(Number(iosMeta.size)) && Number(iosMeta.size) > 0
    ? Math.trunc(Number(iosMeta.size))
    : DEFAULT_IOS_IPA_SIZE;

  const officialDownloadURL =
    typeof iosMeta.url === 'string' && iosMeta.url.trim()
      ? iosMeta.url.trim()
      : `https://github.com/Bireo/Biro/releases/download/v${version}/Biro-iOS-${version}.ipa`;
  const cnDownloadURL = `${CN_PROXY_PREFIX}${officialDownloadURL}`;

  const localizedDescription =
    'Biro 是多源聚合与 4K 网盘直连影院客户端，支持在线高清多源、AI 短剧、PanSou 4K 网盘免囤片直连与 Emby / Jellyfin 私人片库。';

  const baseAppFields = {
    bundleIdentifier: 'io.biro.cinema',
    developerName: 'Biro Team',
    version,
    versionDate,
    versionDescription,
    iconURL: ICON_URL,
    localizedDescription,
    tintColor: '#0A84FF',
    isLanZouCloud: 0,
    size,
    type: 1,
  };

  const officialApp = {
    name: 'Biro',
    ...baseAppFields,
    downloadURL: officialDownloadURL,
  };

  const cnApp = {
    name: 'Biro (国内加速)',
    ...baseAppFields,
    downloadURL: cnDownloadURL,
  };

  const esignDualSource = {
    name: 'Biro 官方软件源',
    identifier: 'io.biro.cinema.source',
    sourceURL: ESIGN_SOURCE_URL,
    sourceicon: ICON_URL,
    apps: [officialApp, cnApp],
  };

  const esignCnSource = {
    name: 'Biro 国内加速软件源',
    identifier: 'io.biro.cinema.source.cn',
    sourceURL: ESIGN_SOURCE_CN_URL,
    sourceicon: ICON_URL,
    apps: [cnApp],
  };

  const altStoreSource = {
    name: 'Biro Official Source',
    identifier: 'io.biro.cinema.altstore',
    sourceURL: ALTSTORE_SOURCE_URL,
    iconURL: ICON_URL,
    tintColor: '#0A84FF',
    apps: [
      {
        name: 'Biro',
        bundleIdentifier: 'io.biro.cinema',
        developerName: 'Biro Team',
        subtitle: '多源聚合与 4K 网盘直连影院',
        localizedDescription,
        iconURL: ICON_URL,
        tintColor: '#0A84FF',
        versions: [
          {
            version,
            date: versionDate,
            localizedDescription: versionDescription,
            downloadURL: officialDownloadURL,
            size,
          },
        ],
      },
    ],
  };

  await fs.writeFile(
    path.join(DOCS_DIR, 'esign-source.json'),
    `${JSON.stringify(esignDualSource, null, 2)}\n`,
    'utf8'
  );
  await fs.writeFile(
    path.join(DOCS_DIR, 'esign-source-cn.json'),
    `${JSON.stringify(esignCnSource, null, 2)}\n`,
    'utf8'
  );
  await fs.writeFile(
    path.join(DOCS_DIR, 'altstore-source.json'),
    `${JSON.stringify(altStoreSource, null, 2)}\n`,
    'utf8'
  );

  console.log(
    `[sync-ios-sources] Generated v${version} sources: docs/esign-source.json (2 routes), docs/esign-source-cn.json (CN route), docs/altstore-source.json`
  );
}

main().catch((err) => {
  console.error('[sync-ios-sources] Failed:', err);
  process.exitCode = 1;
});
