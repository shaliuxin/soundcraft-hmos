# SoundCraft HarmonyOS 移植版（soundcraft-hmos）

SoundCraft 是 [@storytold](https://github.com/storytold) 的开源 DAW（数字音频工作站），纯 Rust 实现，基于 [egui](https://github.com/emilk/egui)。
本项目将其移植到 **HarmonyOS / OpenHarmony**，构建出可在真机安装的 HAP，界面**全中文**。

当前版本：**0.20.1**（跟随上游 `soundcraft/` workspace 版本，不另立版本体系，`versionCode = 2001`）。

## 特性
- 完整 DAW 能力：多轨时间线、录音 / 回放、剪辑（trim / split / 拼接 / 反转 / 剥静音）、EQ 与动态、混音、总线路由、导出，界面**全中文**。
- 基于 XComponent `SURFACE` + NAPI/C++ 桥 + Rust `staticlib`，双架构 `aarch64` / `x86_64` 交叉编译。
- wgpu **GLES** 后端，直接在鸿蒙 `NativeWindow` 上绘制 egui，不经 eframe/winit。
- 界面语言跟随系统：鸿蒙进程无 `LANG` 环境变量，语言由 ArkTS `i18n.System.getSystemLocale()` 注入；CJK 字体宿主注入（否则中文是 tofu 方块）。
- 全量菜单中文化：`i18n` 词典 864 条，覆盖全部 457 个菜单叶子（命不中回落英文，绝不出现空串/方块）。

## 仓库结构
```
soundcraft-hmos/
├── soundcraft/        # 上游 SoundCraft 源码（vendored 在内，使仓库自包含、clone 即可编译）
├── third_party/       # wgpu-hal 鸿蒙 GLES 补丁（30.0.1）
├── native/rust/       # Rust NAPI/FFI 适配层（lib.rs / input.rs / render.rs / bridge.rs / locale.rs / Cargo.toml）
├── native/cpal-ohos/  # cpal 空后端 shim（OHOS 无 libasound，让 soundcraft-playback 可编译、优雅降级为无实时音频）
├── entry/             # ArkTS UIAbility（XComponent、IME、文件选择）
├── AppScope/          # 应用级配置（bundleName io.github.shaliuxin.soundcraft.hmos 等）
├── scripts/           # 构建 / 签名 / 装机脚本
└── signing/           # 本地签名材料（**不入库**，见下方说明）
```

## 构建（需要 DevEco Studio + OpenHarmony SDK）
1. 用 DevEco Studio 打开本工程目录。
2. 配置 `native/rust/.cargo/config.toml` 中的 OHOS clang / sysroot 路径（已按本机环境填好，迁移机器需改）。
3. 编译 native Rust（双架构）：
   ```bash
   cd native/rust
   cargo build --release --target aarch64-unknown-linux-ohos
   cargo build --release --target x86_64-unknown-linux-ohos
   ```
   或直接 `scripts/build_native.sh`（双架构 + 校验产物）。
4. 在 DevEco 中 `Build > Build Hap(s)`（hvigor `assembleHap`），自动链接 `.a` 并签名。

## 关于签名材料
- `build-profile.json5` 内含 AGC 签名口令（`keyPassword` / `storePassword`）与本机绝对路径，属**秘密**，已被 `.gitignore` 排除**不入库**。
- 入库的是无秘密的占位模板 `build-profile.example.json5`：复制为 `build-profile.json5` 后，用 DevEco「Project Structure → Signing Configs」对本工程专属 `bundleName`
  `io.github.shaliuxin.soundcraft.hmos` 重新自动签名，生成绑定此包名 + 设备 UDID 的 Profile。
- **重要**：每个鸿蒙移植项目必须用各自专属的 `bundleName`，切勿复用其它项目的包名（华为 `.p7b` Profile 绑定 bundleName + UDID，复用会与已装/已上架旧 App 撞车）。

## 界面语言与字体（跟随系统）
- 语言：`soundcraft/crates/ui-egui/src/i18n.rs`（`translate()` 词典命中中文化，未命中回落英文）+ `native/rust/src/locale.rs`（宿主注入系统 BCP-47 标签）。
- 字体：CJK 字体路径由宿主桥接注入，鸿蒙字体在 `/system/fonts/HarmonyOS_Sans_SC.ttf`。

## 应用图标
- 图形取自上游 `soundcraft/assets/app-icon/soundcraft-1024.png`（1024×1024 RGBA，透明圆角），由 `scripts/make_icon.py` 生成并同步写入 `AppScope/` 与 `entry/` 两处 `app_icon.png`。
- 鸿蒙启动器按图片实际形状显示，圆角必须自己烘进图里；`AppScope` 与 `entry` 两处必须同步（前者用于应用信息/启动器，后者用于窗口标题栏与 `startWindowIcon`）。

## 许可
上游 SoundCraft 采用其自身许可证（见 `soundcraft/LICENSE-MIT` / `soundcraft/LICENSE-APACHE`）；
vendor 的各 fork 遵循各自上游许可（egui: MIT，wgpu-hal: MIT/Apache）。
适配层与本文档见 [LICENSE](./LICENSE)。
