# Poreader

一个用 Rust + Dioxus 写的本地听书 App：把一个文件夹当成一本书，自动分集，记住每本书听到哪里，支持收藏、改书名、换封面、蓝牙/锁屏控制和睡眠定时。

- UI：Dioxus 0.7（移动端 WebView）
- 播放内核：iOS 用 Swift / AVFoundation，Android 用 Kotlin / MediaPlayer + MediaSession + 前台服务
- 平台通道：`manganis::ffi`，Rust 与原生播放器之间使用同一套 JSON 命令协议
- 数据：全部保存在本机，不上传、不需要账号

这是个人项目，未上架；可用 Xcode 模拟器，或用免费个人团队（Personal Team）自签安装到真机。免费描述文件 7 天有效，过期后需要重新签名安装。

## 功能

- 从系统“文件”选择文件夹导入，递归扫描 `mp3 / m4a / m4b / aac / wav / aif / aiff / caf / flac`，按自然顺序分集
- 自动去掉文件名前面的曲目编号（`01 第一章.mp3` → `第一章`）
- 自动采用文件夹里的 `cover / folder / front / artwork / art` 图片或第一张图片作为封面
- 书架 + 最近收听继续播放、书籍详情、章节列表跳转、迷你播放器
- 每本书独立记录上次播放的章节和位置；App 被强杀后从原生播放器 checkpoint 恢复
- 收藏、修改书名、从相册或文件更换封面
- 播放/暂停、上一集/下一集、±15 秒、拖动进度、0.5×–3× 倍速
- 睡眠定时：15/30/45/60/90 分钟，或“本集播完后停止”；分钟定时在后台继续倒计时
- iOS：后台音频、锁屏/控制中心 Now Playing、耳机线控与蓝牙 AVRCP 上一集/下一集/播放暂停
- Android：MediaSession、MediaStyle 通知（播放/暂停/上一集/下一集）、音频焦点、拔耳机自动暂停、前台服务后台播放
- Android 导入通过 SAF（系统文件选择器）完成，和 iOS 一样不申请全盘存储权限

## 界面

| iOS 书架 | iOS 播放器 |
| --- | --- |
| ![iOS 书架](docs/screenshots/ios-library.png) | ![iOS 播放器](docs/screenshots/ios-player.png) |

| Android 书架 | Android 播放器 |
| --- | --- |
| ![Android 书架](docs/screenshots/android-library.png) | ![Android 播放器](docs/screenshots/android-player.png) |

iOS 和 Android 都把 WebView 绘制到状态栏/手势条下面：自定义入口 `assets/index.html` 用
`viewport-fit=cover`，深色背景铺满全屏，内容通过 `--safe-top`、`--safe-bottom`、`--safe-left`、
`--safe-right` 避开刘海、状态栏和手势区。Android 的 `MainActivity` 还会把真实 `WindowInsets`
注入这些 CSS 变量。Android 冷启动使用深色 Activity 主题和深色 WebView 背景，不再先闪一个未渲染的白色页面。

`assets/main.css` 不依赖 Dioxus 渲染后插入的 `document::Link`，而是由 Rust 内联进初始 HTML 的
`<style>`，因此首次 DOM 出现时布局已经就绪。首个 UI 树由 `#poreader-ready` 标记和 `.page` 就绪检测门控，
加载期间显示深色 POREADER 启动画面，避免出现一帧无样式或半渲染的 HTML：

| Android 系统启动屏 | Android 首帧加载画面 |
| --- | --- |
| ![Android 系统启动屏](docs/screenshots/android-cold-start.png) | ![Android 启动画面](docs/screenshots/android-boot-splash.png) |

## 目录结构

```
src/
  main.rs                    启动入口，feature = app 时加载 UI
  app.rs                    应用状态、启动恢复、事件循环、业务动作
  ui.rs                     Dioxus 组件
  models.rs                 Library / Book / Chapter / Checkpoint
  storage.rs                原子持久化、扫描、导入、封面、单测
  player.rs                 播放器命令协议 + iOS/Android/桌面模拟后端
  android/MainActivity.kt   自定义 edge-to-edge Activity（WindowInsets → CSS 安全区）
  ios/plugin/Sources/PoreaderPlugin.swift
  android/.../PoreaderPlugin.kt
  android/.../PoreaderPlaybackService.kt
  android/.../PoreaderPickerActivity.kt
assets/index.html           WebView 入口（viewport-fit=cover、内联启动画面、首帧就绪门控）
assets/main.css             深色暖金主题与安全区变量
fixtures/sample-book-demo/  用于冒烟测试的 3 集合成示例（TTS，仅测试）
e2e/maestro/                Maestro UI 冒烟流程
```

## 环境要求

- macOS + Xcode（iOS 测试使用 iOS 16+ 模拟器；本项目在 iPhone 17 Pro / iOS 26.4 模拟器验证）
- Rust stable，`aarch64-apple-ios-sim` target
- Dioxus CLI 0.7.x（本项目使用 0.7.12）。仓库里的 `.tools/dx` 是本机下载的调试用 CLI，未提交
- Android（可选）：JDK 17、Android SDK 34、NDK、Gradle 8.x；Rust targets `aarch64-linux-android` / `x86_64-linux-android`
- 本机 Cargo 使用仓库内 `.cargo-home` 和 `.cargo/config.toml` 的 rsproxy 镜像，避免写 `~/.cargo`

安装 iOS 模拟器 target：

```bash
rustup target add aarch64-apple-ios-sim
```

## 构建与运行 iOS

```bash
export CARGO_HOME="$PWD/.cargo-home"

# 1. 构建（首次会编译 Rust + Swift 插件，需要几分钟）
.tools/dx build --ios

# 2. 安装到已启动的模拟器
xcrun simctl install booted target/dx/poreader/debug/ios/Poreader.app
xcrun simctl launch booted dev.poreader.audiobook
```

如果使用 `dx serve --ios`，不要传 `--device`：模拟器直接 `dx serve --ios`，传 `--device` 会按真机目标构建并触发签名。

### iOS 真机安装（免费个人团队）

真机需要：Xcode 已登录 Apple ID 并生成个人团队、iPhone 已连接并在 Xcode 中配对、iPhone 已开启开发者模式，以及一个包含该设备 UDID 的 `iOS Team Provisioning Profile`（Bundle ID `dev.poreader.audiobook`）。

```bash
# 1. 按真机目标构建并签名（dx 会查找本机 Apple Development 证书与描述文件）
CARGO_HOME="$PWD/.cargo-home" .tools/dx build --ios \
  --device "<你的 iPhone 名称>" --codesign true

# 2. dx 只会签主 App，内嵌的 DioxusSwiftPlugins.framework 需要补签
APP=target/dx/poreader/debug/ios/Poreader.app
IDENTITY=$(security find-identity -v -p codesigning | sed -n 's/.*"\(Apple Development:.*\)"/\1/p' | head -1)
codesign --force --sign "$IDENTITY" --timestamp=none \
  "$APP/Frameworks/DioxusSwiftPlugins.framework"

# 3. 用与描述文件一致的有效 entitlements 重签主 App（三把钥匙：
#    application-identifier、com.apple.developer.team-identifier、get-task-allow）
codesign --force --sign "$IDENTITY" \
  --entitlements /path/to/valid-entitlements.plist \
  --timestamp=none "$APP"

# 4. 安装并启动（设备标识用 `xcrun devicectl list devices` 查询）
xcrun devicectl device install app --device <DEVICE_ID> "$APP"
xcrun devicectl device process launch --device <DEVICE_ID> dev.poreader.audiobook
```

首次启动若提示“不受信任的开发者”，在 iPhone 的“设置 > 通用 > VPN 与设备管理”中信任对应的 Apple Development 证书后再打开。

App 的“文件”目录（模拟器）：`文件 > 我的 iPhone > Poreader`。把一本书的文件夹放进这里，再在 App 里点“导入”选择该文件夹。也可以：

```bash
DATA=$(xcrun simctl get_app_container booted dev.poreader.audiobook data)
mkdir -p "$DATA/Documents"
cp -R fixtures/sample-book-demo "$DATA/Documents/夜航船"
```

## 构建与运行 Android

正常网络下：

```bash
export CARGO_HOME="$PWD/.cargo-home"
.tools/dx build --android
adb install -r target/dx/poreader/debug/android/app/app/build/outputs/apk/debug/app-debug.apk
adb shell am start -n dev.poreader.audiobook/dev.dioxus.main.MainActivity
```

Android 版本使用：
- `src/android/build.gradle.kts` 作为 Kotlin 插件库，`dx` 会自动把它合入生成的 Android 工程
- 应用进程内的 `PoreaderNative` 持有 MediaPlayer、MediaSession、通知和 checkpoint
- `PoreaderPlaybackService` 是 `mediaPlayback` 类型的前台服务，通知按钮和锁屏控制都回到同一个状态机
- 透明 `PoreaderPickerActivity` 只负责打开 SAF，避免要求宿主的 `MainActivity` 重写 `onActivityResult`
- `Dioxus.toml` 的 `[application] android_main_activity` 指向 `src/android/MainActivity.kt`，由 `dx` 复制进 app 模块；
  `[android.application] theme = "@style/Theme.AppCompat.NoActionBar"` 让启动窗口和系统 SplashScreen 使用深色背景

注意：`dx` 生成的 Android 工程默认使用 Gradle 9.1。如果所在网络无法下载 Gradle 发行包，可以先用本机缓存的 Gradle 构建已经生成的工程：

```bash
APP=target/dx/poreader/debug/android/app
# 将 gradle-wrapper.properties 的 distributionUrl 改成 file:///.../gradle-8.14.5-bin.zip
(cd "$APP" && ./gradlew :app:assembleDebug --no-daemon)
```

## 测试

主机单元测试（不依赖 iOS/Android）：

```bash
CARGO_HOME="$PWD/.cargo-home" cargo test --no-default-features
CARGO_HOME="$PWD/.cargo-home" cargo clippy --no-default-features --all-targets
```

当前 16 个测试覆盖：自然排序、章节标题编号剥离、扫描过滤、导入/封面、原子保存、损坏文件隔离、checkpoint 合并等。

iOS UI 冒烟使用本机 Maestro（`.tools/maestro-dl/...`，未提交）：

```bash
MAESTRO_CLI_NO_ANALYTICS=1 \
  .tools/maestro-dl/maestro/bin/maestro \
  --udid <SIMULATOR_UDID> test e2e/maestro/smoke.yaml
```

`e2e/maestro/` 里的流程假定 App 已经导入书籍。开始测试前可用 debug hook 准备数据：

```bash
DATA=$(xcrun simctl get_app_container booted dev.poreader.audiobook data)
cp -R fixtures/sample-book-demo "$DATA/Documents/夜航船"
xcrun simctl terminate booted dev.poreader.audiobook
xcrun simctl launch booted dev.poreader.audiobook \
  --dev-clear --dev-import "$DATA/Documents/夜航船" --dev-player
```

## 调试 hook（仅 debug 构建）

启动参数在 `src/app.rs` 的 `dev_options()` 中解析：

| 参数 | 作用 |
| --- | --- |
| `--dev-clear` | 清空 library、books、covers、imports，从空书架开始 |
| `--dev-import <path>` | 绕过系统选择器，直接导入一个文件夹（会先复制） |
| `--dev-autoplay` | 启动时自动播放 |
| `--dev-player` | 直接进入播放器页面 |

例：

```bash
xcrun simctl launch booted dev.poreader.audiobook \
  --dev-clear --dev-import "$DATA/Documents/夜航船" --dev-player --dev-autoplay
```

注意：Android 系统 App 没有可用的 `argv`，因此这些启动参数目前只在 iOS 模拟器和桌面调试中生效；Android 请使用系统选择器导入。

## 已验证（iOS 模拟器）

- 系统文件夹选择器真实导入 3 集示例，自动分集、封面识别、标题编号剥离
- 收藏切换并持久化；中文书名重命名并持久化；相册选图更新封面（JPEG 压缩到 `covers/<bookId>.jpg`）
- 播放/暂停、进度、倍速、上一集/下一集、自动播完一集切下一集、整本听完
- “本集播完后停止”睡眠定时：播完当前集自动切到下一集并暂停
- 30 分钟睡眠定时：设置提示、剩余倒计时胶囊、重新打开弹窗、内联“关闭定时”与提示
- 强杀 App 后重新启动，从原生 checkpoint 恢复章节和位置
- 首页“已听完 · 点击重新播放”从第一集重新开始；迷你播放器正常
- 切到后台 6 秒后回到前台，进程未重启、播放位置继续前进（后台音频）
- MediaRemote 日志确认 `MPNowPlayingInfoCenter` 已注册标题、书名、3 集队列和 768×768 封面；当前 iOS 26.4 模拟器截图中锁屏/控制中心的媒体组件渲染为系统模糊层，视觉上未能在模拟器截图中确认，建议在真机/真实 AirPods 上复核
- Info.plist 含 `UIBackgroundModes = audio`、文件共享 keys、bundle id `dev.poreader.audiobook`
- 全屏修复（iOS 26.4 模拟器）：`viewport-fit=cover` 生效，顶部渐变绘制到状态栏后面，底部导航背景绘制到手势条后面，文字和按钮仍位于安全区内；截图见 `docs/screenshots/ios-library.png`、`ios-player.png`
- 首帧修复：内联样式与就绪门控同样用于 iOS 构建，模拟器最终界面截图已更新；逐帧录像验证在 Android 模拟器上完成
- 真机（iPhone 14 Pro / iOS 27.3）：全屏修复版本（前一轮构建）已启动并验证进程正常；包含内联样式与启动画面的最终版本已重新签名并覆盖安装，免费描述文件有效期 7 天，过期后需重新安装

## 已知限制

- 使用免费个人团队自签真机，未配置付费开发者账号或 App Store 上架；描述文件 7 天有效
- 模拟器没有真实蓝牙外设，蓝牙 A2DP/AVRCP 和车机行为需真机验证；代码路径已实现音频路由变化、拔出暂停和 remote command
- iOS 26 模拟器的锁屏/控制中心截图存在系统玻璃层渲染问题，因此 Now Playing 的视觉验证建议在真机完成
- Android 插件已通过 Gradle 编译并打包为 APK；本机连接的 Android 设备安装被系统“USB 安装”策略拦截，冒烟测试使用新创建的模拟器进行（见下）
- 目前没有跨设备同步、在线书源或 DRM 处理；导入后文件复制到 App 私有目录，删除 App 会一起删除

## Android 验证记录

- `src/android` 单独 `assembleDebug` 成功
- `dx build --android` 完成 Rust/资源打包；生成的 Gradle 工程在把 wrapper 指向本地 Gradle 8.14.5 后 `:app:assembleDebug` 成功
- APK：`target/dx/poreader/debug/android/app/app/build/outputs/apk/debug/app-debug.apk`
- 早期 APK 在模拟器启动时 JNI `FindClass` 找不到插件类；已改为通过 Activity 的 `ClassLoader.loadClass` 加载 `dev.poreader.plugin.PoreaderPlugin`；同时修复了 Android 上 `std::env::args()` 导致的启动 panic
- 在本机新建的 Android 14 模拟器（arm64-v8a）上实际验证：
  - 全屏修复：`MainActivity` 开启 edge-to-edge，书架与播放器背景绘制到状态栏/手势条后面，UI 树中页面标题与底部导航仍在安全区内，不重叠系统条（见 `docs/screenshots/android-library.png`、`android-player.png`）
  - 冷启动修复：连续截屏序列为“深色系统 SplashScreen `#303030` → 深色 `POREADER` 启动画面 → 完整样式的书架”，没有白色帧，也没有裸 HTML 或半渲染帧。`Dioxus.toml` 的 `[android.application] theme` 固定为深色的 `Theme.AppCompat.NoActionBar`；`assets/main.css` 内联进初始 HTML，首帧门控在 Dioxus 根节点和 `.page` 就绪后才显示主界面（见 `docs/screenshots/android-cold-start.png`、`android-boot-splash.png`）
  - 安装、启动、书架首屏正常
  - 通过系统 SAF 文件夹选择器导入 3 集示例书，自动分集并识别 `cover.png`
  - 开始播放进入播放器，`library.json` 同步进度；播放到该章末尾后自动切到下一集，直到整本听完
  - 通知正常显示“第1集 · 第一章 夜航船 / 夜航船”，包含上一集、播放/暂停、下一集、关闭 4 个动作
  - MediaSession 处于 active，元数据与队列正确；通过 `adb shell cmd media_session dispatch play|pause` 触发远程播放/暂停，第 1 集重启与暂停位置均正确
  - 播放时按 HOME 进入后台 6 秒，进程仍在、`PoreaderPlaybackService` 以 `isForeground=true` 运行、MediaSession 状态为 `PLAYING`
- 尚未在 Android 上手工验证的项目：睡眠定时的实际到点行为、换封面/改书名/收藏、拔耳机自动暂停、真实蓝牙设备按键；这些使用与 iOS 相同的 Rust UI/协议，但原生端需要真机复核
