<p align="center">
  <img src="assets/icons/tom-sketch.svg" alt="Tom Icon" width="112" height="112" />
</p>

<h1 align="center">Tom</h1>

<p align="center">
  <strong>极致轻量的 Windows 11 摇晃放大鼠标定位工具（类 macOS 体验）</strong><br/>
  <sub>Ultra-lightweight macOS-style "Shake Mouse to Locate" utility for Windows 11, written in pure Rust & Win32 API.</sub>
</p>

---

## 为什么叫 Tom？

因为《猫和老鼠》（*Tom and Jerry*）里的 **Tom**，每天都在满屏幕找 **Mouse**（老鼠 / 鼠标）。

日常使用高分屏或多显示器时经常一转眼找不到光标。macOS 原生支持「快速摇晃鼠标短暂放大」，而 Windows 11 默认缺失这一特性，PowerToys 又过于庞大。**Tom** 只专注做好这一件事，把体积、内存和延迟压到极致。

## 核心特性

- **极致轻量**：纯 Rust + 原生 Win32 API（零 GUI 框架、零 D2D/GDI+ 重型依赖、静态链接 CRT），单文件仅 **~295 KB**，空闲常驻内存 **~1.4 MB**，静止时 **0% CPU**。
- **单光标零延迟（硬件/DWM 层）**：使用纯 Rust 精确多边形 SDF 实时渲染 32-bit 矢量抗锯齿大光标，通过 `SetSystemCursor` 直接驱动系统真实光标放大与回缩——屏幕上**只有一个鼠标**、无双光标重影、**0ms 跟随延迟**，在任务管理器与管理员窗口之上同样生效。
- **不卡鼠标手感的 Raw Input 检测**：基于异步 `WM_INPUT` 相对位移与正反双方向均衡校验，不阻塞鼠标链路，高回报率鼠标同样丝滑；到达屏幕边缘依然可精准触发。
- **原生 Win11 轻量设置页**：右键托盘图标提供极简「设置 / 退出」，设置窗按需创建、关闭即销毁（不增常驻内存），支持实时调节：
  - **触发灵敏度**（`1 ~ 100` 宽区间对数曲线，兼容触控板到高 DPI 游戏鼠）
  - **放大倍数**（`2.0x ~ 6.0x`）
  - **持续时间**（`0.2 秒 ~ 3.0 秒`）
  - **光标样式**（macOS 黑底白边 / Windows 白底黑边）
  - **开机自启动**
- **默认游戏与全屏免打扰**：自动识别 D3D 独占全屏、系统光标隐藏态（FPS / 3D 锁视角）及无边框全屏游戏，玩游戏快速甩枪时静默不误触；无边框全屏在多屏场景下仅抑制其所在的显示器。
- **多屏高 DPI 适配**：支持 Per-Monitor DPI Aware v2，混搭不同缩放比例的多显示器均清晰锐利。

## 安装使用

1. 前往 [Releases](https://github.com/lancer1126/tom/releases) 页面下载最新的 **`Tom-Setup-x.x.x-x64.exe`** 安装包；
2. 双击安装（用户级安装，无需管理员权限），安装完成后自动驻留系统托盘；
3. 快速来回摇晃鼠标即可放大定位；右键托盘图标点击 **「设置」**（或双击图标）可实时微调手感。

## 本地从源码构建

需要 Rust 工具链（MSVC）与 Windows SDK（含 `rc.exe`）：

```powershell
# 运行单元测试
cargo test

# 编译静态 CRT Release 可执行文件 (target\release\tom.exe)
cargo build --release

# 一键打包 Inno Setup 安装包（需安装 Inno Setup 6）
.\scripts\package.ps1
```

## 项目结构

```text
tom/
├── src/
│   ├── main.rs        # Win32 消息循环、Raw Input 监听与单实例互斥
│   ├── detector.rs    # 摇晃识别算法与缓动缩放状态机
│   ├── renderer.rs    # 纯 Rust 2D 多边形 SDF 矢量抗锯齿光标渲染
│   ├── cursor.rs      # SetSystemCursor 系统光标动画与安全恢复
│   ├── settings.rs    # 按需创建的原生 Win32 ComCtl32 v6 设置窗口
│   ├── tray.rs        # 系统托盘图标与极简右键菜单
│   └── config.rs      # 原生注册表配置与开机自启管理
├── assets/            # 素描风矢量图标与多尺寸 tom.ico
├── installer/         # Inno Setup 6 安装包脚本
└── scripts/           # 一键构建与打包脚本
```
