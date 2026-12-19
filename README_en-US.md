[简体中文](./README.md) | [English](./README_en-US.md)

<h1 align="center">
  <img src="./docs/img/logo.png" alt="UESTCLink Logo" width="128" />
  <br>
  UESTCLink
  <br>
</h1>

<h3 align="center">
An automatic login tool for the UESTC campus network
</h3>

## Introduction

1. Supports separate network adapters and login settings for Ethernet and Wi-Fi.
2. Checks your connection in the background and signs you in when needed.

## Preview

<p align="center"><img src="./docs/img/uestclink-en-US.png" alt="UESTCLink preview" width="420" /></p>

## Usage

Latest release: [GitHub Releases](https://github.com/yetex1t/uestclink/releases)

1. Open UESTCLink. Approve the administrator prompt on Windows. On Linux and macOS, run the app as a regular user.
2. Select a connection and choose automatic or manual adapter selection. For Ethernet, also select the network type.
3. Enter your student ID and password, then click **Create service**. The service runs in the background. To stop automatic login, select the connection and click **Delete service**.

## Development

### Dependencies

| Component | Requirement |
|---|---|
| [Rust](https://rust-lang.org) | Latest stable release |
| [GPUI](https://gpui.rs) | `0.3.0`, fetched by Cargo |

### Cargo

Install the dependencies listed below for your platform, then run these commands from the project root.

```sh
# Build a debug executable
cargo build --locked

# Build and run in debug mode
cargo run --locked

# Build a release executable
cargo build --release --locked

# Build and run in release mode
cargo run --release --locked
```

### Windows

Install [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) or [Visual Studio](https://visualstudio.microsoft.com/vs/). Select the **Desktop development with C++** workload and make sure it includes MSVC and the Windows SDK. Use the Rust MSVC toolchain and open Developer PowerShell.

```powershell
# Build
.\build-windows.ps1

# Package
.\build-windows.ps1 --package
```

### Linux

Install the [GPUI system dependencies](https://gpui.rs/docs/platforms/linux/) for your distribution. The background service requires systemd 256 or later.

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

For packaging, install [nFPM](https://github.com/goreleaser/nfpm) and make sure `nfpm` is on your `PATH`.

```sh
# Build
sh build-linux.sh

# Package
sh build-linux.sh --package
```

### macOS

Run `xcode-select --install` to install the Xcode Command Line Tools. Once installation finishes, add both Rust targets for a universal build. The app requires macOS 12 or later.

```sh
# Add Rust targets
rustup target add aarch64-apple-darwin x86_64-apple-darwin

# Build
bash build-macos.sh

# Package
bash build-macos.sh --package
```

## Acknowledgements

- [Rust](https://rust-lang.org/) - Core features and background service.
- [GPUI](https://gpui.rs/) - Graphical user interface.

## License

[MIT](LICENSE)
