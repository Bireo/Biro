# Biro AI 短剧和搜索联想独立验收

本目录所有资源标题、片源、URL、剧集、收藏和续看记录均为合成测试数据。`fixture.invalid` 并非可播放资源，不要访问。测试不读取真人账户、用户片库/配置，不从外部下载媒体或扩展。Windows 上新建的 Rust probe、浏览器用户目录、缓存和临时文件在 `<project-volume>:\Biro-Verification\ai-short-review`，不启动 Cargo 全量编译，不使用正常 Biro 配置目录。

## 按验证层级运行

从仓库根目录运行。需要已有 Python、Rust 编译器；浏览器测试需要已有 Playwright Python 包和已有 Edge。无需安装浏览器或下载内容。

```powershell
$env:PYTHONDONTWRITEBYTECODE = '1'
$env:PYTHONUTF8 = '1'
$env:TEMP = '<project-volume>:\Biro-Verification\ai-short-review'
$env:TMP = $env:TEMP
$project = (Get-Location).Path
$browser = 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
python -B scripts/ai_short_acceptance/acceptance.py selftest
python -B scripts/ai_short_acceptance/core_probe.py --project $project --out "$env:TEMP\ai-core-evidence.json"
python -B scripts/ai_short_acceptance/suggest_core_probe.py --project $project --out "$env:TEMP\suggest-core-evidence.json"
python -B scripts/ai_short_acceptance/suggest_ui_smoke.py --project $project --browser $browser --out "$env:TEMP\suggest-ui-evidence.json"
python -B scripts/ai_short_acceptance/ui_smoke.py --project $project --browser $browser --out "$env:TEMP\ai-ui-evidence.json"
```

- `fixtures.json`：23 个正反 MacCMS 型候选与来源能力、制作证据、7 组预期唯一作品、虚构 API 响应卡片、缺首集/不同线路次序和逐集续播契约。源确实声明 AI，但 AI 创作子类型未知的作品进入 `unknown`；AI 制作证据本身未知的作品不属于专区。已确认制作与片源单方声明不能混为一谈。
- `acceptance.py selftest`：独立校验器自身 15 项故意污染测试（误识别、错误去重、分页、错集与进度）。这不是产品测试。`check <observations.json>` 验证实测导出的分类/分组、列表分页、错误重试与逐集进度观察。`mock` 仅生成测试校验器的数据格式，不得作为产品证据。
- `core_probe.py`：临时 `rustc` 编译实际 `ai_short_core.rs`，针对 23 个候选、7 工作分组、来源反序、四种子类、确认与来源筛选、4 页排序以及不同源状态。这里从原始合成行到 `Candidate` 的映射是测试用的受控映射，未验证实际 HTTP 来源解析。
- `suggest_core_probe.py`：编译实际 `search_suggest.rs`，验证单字、连续缩窄、完全匹配优先、受信别名及拼音、不猜拼音首字母、专区 scope 隔离、低清过滤、同名异作保留、已验证身份去重、分页与输入/索引上限。
- `suggest_ui_smoke.py`：真实 Edge 加载实际 `search-suggest-ui.js` 与 CSS，人工控制异步回复顺序、错误和空结果，覆盖 IME、键盘精确选择、scope、错误响应、取消和销毁。UI 测试不代替 Rust 搜索排名或真实 HTTP 联调。
- `ui_smoke.py`：真实 Edge 加载实际 Biro 前端，所有 URL 统一拦截，仅允许读取仓库静态资产和在内存中返回合成 API，127/实际用户服务均不会被调用。1280 desktop、320 iOS26 模拟、390 Android 模拟，验证一级入口、无横向溢出、海报缺失占位、类型/证据/来源筛选、分页错误与快照混批拒绝、健康空/失败/部分收录状态、同名不同 ID、既有收藏 API、精确详情、同名错误响应与旁路线路拒绝、专区和全局联想、无片源续看拒绝泛搜。移动端是 Chromium 视口模拟，不代表真实 iOS WebKit/Android 容器。续看用例无视频，验证入口与隔离，不测 seek/帧输出或原生播放器。

## 产品契约与风险边界

- 一级专区 route 和搜索 scope 是 `ai_short_drama`；后端媒体 backing kind 为 `series`，稳定 ID 命名空间 `ai-short:`，并通过 `ai_short` 的 status/category/evidence 识别。单集上新不变成电影。
- 对方未提供明确 AI 创作来源证据、没有稳定 provider ID、普通短剧/动漫、AI 主题电影、教程或解说不可误当 AI 短剧。未经受信映射/授权的任意 JSON 字段不能视为创作者确认声明。
- 同名/同年不是同一作品。只有可信 canonical identity 且冲突检查通过才允许融合。缺首集、多源线路不同顺序不得按数组索引配对。逐集续看必须识别稳定 episode ID，而不是 `episode_index`。
- 未核对的真实媒体/provider 不能宣称当前已有资源、许可、在线或可播放。真正源能力、实际服务 HTTP、源解析和流地址解析、逐集 seek 与实际移动平台需另做隔离集成验证。

## 验收记录（本地开发快照，2026-12-28）

`acceptance.py selftest`：15 故意污染用例全部被拒绝。
`core_probe.py`：23 分类用例、7 唯一工作、逆序稳定、四类和 source/status、状态区分均通过。
`suggest_core_probe.py`：首字 `凡` → 5，`凡人` → 3，`凡人修` → 2，完整 `凡人修仙传` → 2，精确项首位；10 个额外行为断言通过。
`suggest_ui_smoke.py`：13 个实际 UI 行为断言，0 pageerror。
`ui_smoke.py`：桌面 16、iOS 模拟 8、Android 模拟 8 个行为断言全通过，3 个视口均无页面异常、无外部请求。实际日志为 E 盘隔离目录内 JSON；本仓库不附任何用户数据。
