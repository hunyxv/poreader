# iOS UI 冒烟测试

这些 Maestro 流程在 iPhone 17 Pro / iOS 26.4 模拟器上验证过。流程假定 App 已经构建、安装，并且播放器队列里有一本 3 集的测试书。

## 准备

```bash
export CARGO_HOME="$PWD/.cargo-home"
.tools/dx build --ios
xcrun simctl install booted target/dx/poreader/debug/ios/Poreader.app
```

把示例书放进模拟器“文件”目录，并通过 debug hook 直接导入：

```bash
DATA=$(xcrun simctl get_app_container booted dev.poreader.audiobook data)
cp -R fixtures/sample-book-demo "$DATA/Documents/夜航船"
xcrun simctl terminate booted dev.poreader.audiobook
xcrun simctl launch booted dev.poreader.audiobook \
  --dev-clear --dev-import "$DATA/Documents/夜航船" --dev-player
```

## 运行

使用你自己的 Maestro 可执行文件（没有全局安装时，可设置 `MAESTRO` 环境变量指向下载的 CLI）：

```bash
export MAESTRO_CLI_NO_ANALYTICS=1
MAESTRO=/path/to/maestro

$MAESTRO --udid <SIMULATOR_UDID> test e2e/maestro/player-controls.yaml

# 每个流程都会从暂停在第一章的状态开始；重置后再跑第二个
xcrun simctl terminate booted dev.poreader.audiobook
xcrun simctl launch booted dev.poreader.audiobook \
  --dev-clear --dev-import "$DATA/Documents/夜航船" --dev-player
$MAESTRO --udid <SIMULATOR_UDID> test e2e/maestro/sleep-chapter-end.yaml
```

## 备注

- 不要在流程里使用 `hideKeyboard`：iOS 模拟器上它可能误触到弹窗 backdrop。
- 示例章节只有 12 秒左右，因此两个流程都尽量在第一章播完前完成操作；`sleep-chapter-end` 会等待自然播完。
- 换封面/系统文件选择器属于系统进程 UI，Maestro 只能按坐标点击，不适合作为稳定的 CI 流程；这部分已手工验证，见根目录 README。
