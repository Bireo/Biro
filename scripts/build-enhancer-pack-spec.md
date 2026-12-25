# Windows 可选 AI 增强包规范（RTX 3060 6GB 协同版）

为保持主安装包极致轻量，桌面端重型神经网络模型（TensorRT FP16 局部 ROI 去水印 + RIFE 补帧）通过独立可选目录 `windows_enhancer_pack_dir` 挂载，并复用 `core-player::orchestrator::verify_pack_sha256` 进行完整性校验。

## 标准目录结构

```text
<windows_enhancer_pack_dir>/
├── manifest.sha256                # 各模型文件 SHA-256 校验表
├── models/
│   ├── lama_roi_fp16.onnx         # 局部 ROI 轻量修复模型 (~38 MB，仅处理 <=8% 命中区域)
│   ├── rife_v4.25_lite.onnx       # RIFE 4.25 Lite 补帧模型 (6GB 显存默认 scale=0.5)
│   └── rife_v4.26_heavy.onnx      # (可选) 12GB+ 旗舰卡高阶补帧模型
└── scripts/
    └── cinema_pipeline.vpy        # 由 core-player::roi_inpaint_vpy 动态生成：单节点串联 ROI_Inpaint -> RIFE
```

## RTX 3060 Laptop 6GB 显存协同规则（由 `core-hw` 自动守护）

1. **并行同开**：同时开启「AI 去水印 (`AutoAiInpaint`) + RTX VSR + RIFE」时，优先保全去水印与超分，自动将 RIFE 钳位至安全档位（`TemporalSmooth` / `RifeLiteHalfScale`）。
2. **动态退避**：运行时显存占用 `>= 86%` 或温控触发时，按序平滑退避：
   - 第 1 顺位：RIFE 逐级降级（`RifeHighFull -> RifeLiteHalfScale -> TemporalSmooth`）；
   - 第 2 顺位：`AutoAiInpaint` 无感平滑切回零显存占用的 `AutoTemporal`（绝不突然关停净化导致水印闪现）；
   - 第 3 顺位：重型超分降级至 `Anime4K_S / CAS`。
