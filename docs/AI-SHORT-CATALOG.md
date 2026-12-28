# AI 短剧资源：统一来源、独立分类

## 来源和用户权限

- 一级导航 view = `ai_short_drama`，详情/播放媒体类型仍为 `series`，无需迁移已有媒体类型、收藏或续看记录。
- AI 短剧与普通分类共用 **现有资源站管理**，统一通过 `/api/vod/sources` 使用 source ID、全局启用状态、优先级和能力信息。所有既有已启用来源默认自动检测明确 AI 分类，不需在专区另行授权。历史 `ai_short_sources_v1` 仅保留明确 opt-out 和可选精确分类映射；默认不写该配置，不新增独立授权页，不改变已禁用来源。
- 对既有 MacCMS 来源只将可信的结构化 AI 类别/标签纳入候选。公开目录响应只证明来源声明及元数据可读，不能证明内容版权、制作过程、媒体播放可用性或授权归属。不会因为公开标题就声称可播或未经授权添加来源。
- 官方目录适配器共用同一来源列表：央视《中国神话》为已核对的六集官方节目策展链接；Hollywood.AI 是经官方开发者文档确认的 read-only AI 作品目录 API（国际来源，可选默认关）。官方目录只提供 `official_watch` 原站入口，不解析、转接或下载其媒体，不写本地播放进度。央视保留真实单集标题/链接；不编造时长、评分、地区或剧集数。
- 不将官方 metadata-only/外链来源用于普通 MacCMS 标题搜索、premium 补源、线路选择或播放器流注册。

## 分类证据、身份和分集

`ai_short_core.rs` 是纯分类/身份/分页模块。精确归一化明确 taxonomy（如 AI短剧、AIGC短剧、AI真人短剧、AI漫剧、AI动画短剧）；通用短剧类别仅在条目具备明确结构化 AI 制作标签时准入，不按标题或简介猜 AI。普通短剧、普通动画、教程、解说、蹭词、成人/低质量过滤及矛盾分类保持保守。一般目录不把明确 AI taxonomy 重新归并为普通影视。

当前 MacCMS 只输出 `source_declared`，不能称已独立核实实际 AI 生成过程。结构化明确单一来源类别为 moderate，多重明确结构化证据可为 strong；核心未来支持可信的已核实创作者声明或用户确认 `confirmed`，不会把普通关键词自动晋升。风格 `live_action|comic|animation|unknown` 有实际出处，无字段时未知。

条目使用 `ai-short:p:<source_id hex>:<provider_id hex>`（有界稳定身份），同名但不同来源 ID 不合并、不污染普通影视收藏。核心仅在有经核实权威作品 ID且年份和风格相容时允许跨源合并；现有普通 MacCMS 不启用猜测合并。官方剧集使用真实官方作品稳定 ID；若官方单集编号存在不同季重复，展示以官方为准的标记，不伪造季号或自动连续播放。

详情直接进入 exact provider ID 查询，不走旧全网同名匹配。`GET /api/detail/series/{id}` 保留请求 ID 与现有 UI 类型，且重新验证来源资格。打开既有授权的原生源详情后才允许正常 Biro adapter 尝试解析可播放线路，无合法线路仍是 metadata-only；禁止虚假同名替代。原生分集按明确季/集编号匹配，缺集不按数组位置补播，特殊集使用来源/线路身份的长度有界 SHA-256。

## 目录、海报与分页

- 分类发现和浏览使用现有来源公开 `ac=list`（精确类型 ID+频道元数据），不扫描播放链接，不以标题关键词宣称类别。缓存支持/无明确类别/失败等实际能力；来源设置变更立即失效。
- MacCMS 的标准 list 接口往往只返回标题、分类和备注。可视页需封面时，仅对同一已配置来源精确 provider ID 批量请求其公开 metadata detail：每页最多 24 缺图，每批至多 8 ID，并发至多 4，3.5秒总预算。Typed envelope 只反序列化 ID、分类、标题、公开海报、年份、备注，忽略所有 media/play 字段，不访问播放 URL 或流；严格同 ID、分类及标题匹配，海报仅接受安全公共 HTTP(S) raster URL 并作有限 DNS 公网验证。不凭标题为同名剧配图，不把失败或无封面条目删除，正常保留同款占位。
- 官方目录外链如无合法公开封面，则保留同款占位。来源/地区/年份/评分筛选使用实际字段：未知不假设为中国大陆或高分，评分缺失排序靠后。
- 默认每页24，最大60。服务采用固定、去重、可解释的索引快照，在明确有界网络扫描内提供丰富条目。能力探测最多32源、实际选择最多10个 MacCMS 源、每源最多4类、每精确类别至多4页、每源120条，保护公共端点及内存。国际/国内官方目录独立使用自己的合法只读适配器。
- `snapshot_id` 使翻页不混杂；3分钟重用，租期最多30分钟；源配置/授权改变或快照过期返回409，提示第一页刷新。缓存海报不重新生成旧页的排序；新快照使用已有可信缓存补充可用字段。暂时失败可在同一源配置/过滤条件下保留30分钟内真实成功元数据并标 `stale/partial`；被关闭的来源不得恢复。搜索联想仅查询当前已准入的本地缓存。
- `source_status`：ready、empty、unavailable、partial；附真实来源查询/成功计数、`source_revision`、`scan_truncated`，不声称全网无更多资源或将上游总数当去重数量。

## API

`GET /api/ai-short-dramas?category=all|live_action|comic|animation|unknown&status=all|source_declared|confirmed&source=all|<id>&q=&sort=hot|newest|rating|title&year=全部&region=全部&page=1&page_size=24&snapshot_id=...`

响应 `ok`、`items`（WebMediaCard 原字段 + `ai_short`）、`page/page_size/total/has_more`、`classified_count`、`snapshot_id/source_revision`、`source_options`、`available_years/available_regions/has_ratings`、`source_status/sources_queried/sources_succeeded/scan_truncated/stale/stale_sources`。 `item.ai_short` 字段包括 `status/category/confidence/source_count/evidence/availability`，外链条目有 `official_watch_url`、`official_episode_links`、`numbering_ambiguous`、真实创作者、语言和已知集数；缺字段明确显示未知。

`availability=metadata_only` 表示元数据可查、实际媒体未验证；`native_source` 表示原生来源详情已提供实际线路，不表示已测试实播或版权独立验证；`official_watch` 仅允许固定官方 HTTPS 页面链接和明确集 ID。普通来源设置页合并 AI 能力状态；历史侧车接口只为兼容保留，不是用户必填项。

## 验收边界

Rust 分类/ID/分页、分集归一、官方元数据/外链过滤与公共海报类型检查测试位于对应 crate 模块；`cargo test --locked -p cinema-server --lib ai_short`、`cargo test --locked -p cinema-server --lib episode_identity`。真实服务集成测试使用独立合成 SQLite、loopback MacCMS 和原创无声视频，不读取用户私人库，不用合成资源冒充线上版权可用内容。公开源实际检查限合法元数据，不下载、转接或播放外部影片/音乐。

iPhone 原有 SwiftUI玻璃滑动胶囊六项均直达，iOS26仍使用官方 glassEffect，不藏入 More；iPad胶囊窄屏可滑动，保持单WKWebView。静态 `node --test scripts/test_ai_short_native_nav.mjs` 验证路由和320pt触点计算，不等于iOS实机验收。
