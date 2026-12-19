[简体中文](./README.md) | [English](./README_en-US.md)

<h1 align="center">
  <img src="./docs/img/logo.png" alt="UESTCLink Logo" width="128" />
  <br>
  UESTCLink
  <br>
</h1>

<h3 align="center">
一款电子科技大学校园网自动登录工具
</h3>

## 介绍

1. 支持有线和无线连接，可分别选择网卡、设置登录信息。
2. 后台服务会检查网络连接，并在需要时自动登录校园网。

## 预览

<p align="center"><img src="./docs/img/uestclink-zh-CN.png" alt="UESTCLink preview" width="420" /></p>

## 使用

最新版本：[GitHub Releases](https://github.com/yetex1t/uestclink/releases)

1. 打开 UESTCLink。在 Windows 上，按提示授予管理员权限。在 Linux 和 macOS 上，以普通用户身份运行即可。
2. 选择连接方式，保留「自动选择网卡」或手动指定网卡。有线连接还需选择网络种类。
3. 输入学号和密码，点击**创建服务**。服务创建后会在后台运行。如需停止自动登录，选择对应的连接方式，点击**删除服务**。

## 开发

### 依赖

| 组件 | 要求 |
|---|---|
| [Rust](https://rust-lang.org) | 最新稳定版 |
| [GPUI](https://gpui.rs) | `0.3.0`，由 Cargo 自动下载 |

### Cargo

按下方对应平台的说明安装依赖后，在项目根目录执行以下命令。

```sh
# 编译调试版
cargo build --locked

# 编译并运行调试版
cargo run --locked

# 编译发布版
cargo build --release --locked

# 编译并运行发布版
cargo run --release --locked
```

### Windows

安装 [Microsoft C++ 生成工具](https://visualstudio.microsoft.com/visual-cpp-build-tools/) 或 [Visual Studio](https://visualstudio.microsoft.com/vs/)，勾选**使用 C++ 的桌面开发**工作负载，确保包含 MSVC 和 Windows SDK。选择 Rust 的 MSVC 工具链，打开 Developer PowerShell。

```powershell
# 编译
.\build-windows.ps1

# 打包
.\build-windows.ps1 --package
```

### Linux

根据发行版安装 [GPUI 系统依赖](https://gpui.rs/docs/platforms/linux/)。后台服务需要 systemd 256 或更高版本。

**Debian / Ubuntu**

```sh
sudo apt update
sudo apt install build-essential pkg-config libfontconfig-dev libvulkan1 \
  libxcb1-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev
```

**Fedora / RHEL**

```sh
sudo dnf install gcc pkgconf-pkg-config fontconfig-devel vulkan-loader \
  libxcb-devel wayland-devel libxkbcommon-devel libxkbcommon-x11-devel
```

**Arch Linux**

```sh
sudo pacman -S --needed gcc pkgconf fontconfig vulkan-icd-loader \
  libxcb wayland libxkbcommon libxkbcommon-x11
```

打包前请安装 [nFPM](https://github.com/goreleaser/nfpm)，并确保 `nfpm` 所在目录已加入 `PATH`。

```sh
# 编译
sh build-linux.sh

# 打包
sh build-linux.sh --package
```

### macOS

运行 `xcode-select --install` 安装 Xcode 命令行工具。安装完成后，添加 Apple 芯片和 Intel 对应的两个 Rust 编译目标，以构建通用版应用。应用要求 macOS 12 或更高版本。

```sh
# 添加编译目标
rustup target add aarch64-apple-darwin x86_64-apple-darwin

# 编译
bash build-macos.sh

# 打包
bash build-macos.sh --package
```

## 致谢

- [Rust](https://rust-lang.org/) - 编写核心功能和后台服务。
- [GPUI](https://gpui.rs/) - 构建图形界面。

## 许可

[MIT](LICENSE)
