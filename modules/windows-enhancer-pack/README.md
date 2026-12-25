# Windows Optional AI Enhancer Pack (按需独立下载模块)

为了严格控制主安装包体积极简（主安装包不包含 GB 级 AI 运行时），Windows 端满血 AI 补帧与高阶硬件管线以**按需独立模块包**形式挂载：

## 目录结构（解压校验 SHA256 后）
```text
<AppData>/PersonalCinema/enhancer-pack/
├── manifest.json            # 版本号、SHA256、最低显存要求 (core-player 校验)
├── vapoursynth/             # 便携式 VapourSynth + Python 嵌入式运行时
├── plugins/
│   ├── vsmlrt.dll           # amusementclub/vs-mlrt (TensorRT FP16 / DirectML 后端)
│   └── models/
│       ├── rife_v4.25_lite/ # 6GB-8GB 显存安全档（如 RTX 3060 Laptop）
│       └── rife_v4.26_heavy/# ≥12GB 显存旗舰档
└── scripts/
    └── rife_adaptive.vpy    # 由 core-player 按实时硬件画像动态生成（含转场检测防撕裂）
```

## 安全机制
1. **默认不自动下载、不强行开启**：用户可在设置页或播放器画质实验室按需一键安装/卸载。
2. **显存与热负载自适应**：
   - VRAM < 7.5GB（如 6GB 独显）：1080p 自动启用 `rife_v4.25_lite` + `scale=0.5` 显存护栏，4K 保持轻量 `tscale=oversample` 防 OOM。
   - 非 NVIDIA 显卡自动切 DirectML FP16 后端；播放期间若丢帧率或 VRAM 触发告警，由 `core-hw` 看门狗平滑降级回轻量防抖。
