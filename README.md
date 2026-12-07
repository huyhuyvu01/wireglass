# Wireglass

USB mirroring and control for trusted iPhones and iPads running iOS or iPadOS 27.x.

**Source preview.** Tested on Ubuntu 24.04 with an iPhone 14 Plus. Windows is experimental. iPad and first-time device setup still need hardware testing.

## Downloads

Get the x64 Windows setup `.exe` or Ubuntu 24.04 `.deb` from a successful [Actions run](https://github.com/huyhuyvu01/wireglass/actions/workflows/ci.yml). Both include the Python sidecar and its libraries. Run the Windows installer or install the Ubuntu package with `sudo apt install ./wireglass_*_amd64.deb`. Windows USB access still requires [Apple Mobile Device Support](https://www.apple.com/itunes/download/win64).

## Build from source

### Ubuntu

Install Rust with rustup and use Python 3.12. Run from the repository root.

```sh
sudo apt install build-essential git pkg-config python3-venv usbmuxd libfontconfig1-dev \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libvulkan1 mesa-vulkan-drivers
python3 -m venv .venv
.venv/bin/python -m pip install -r requirements.txt
cargo run --locked
```

### Windows (experimental)

Install Rust with the MSVC toolchain, Git, Python 3.12 x64, and Visual Studio Build Tools with **Desktop development with C++** and a Windows SDK. For USB, install Apple Mobile Device Support through [iTunes](https://www.apple.com/itunes/download/win64).

```powershell
rustup default stable-x86_64-pc-windows-msvc
py -3.12 -m venv .venv
.\.venv\Scripts\python.exe -m pip install -r requirements.txt
cargo run --locked
```

## Connect

Plug in and unlock the device, then click **Connect**. Tap **Trust** and enable **Developer Mode** on the device when prompted. Wireglass downloads and installs the Apple developer image if needed. Click and drag in the mirror to control the device. Press **F6** to switch keyboard focus between the mirror and desktop controls.

## Development

Run `cargo run --locked -- --demo` to try the viewer without a device. [CI](.github/workflows/ci.yml) builds and tests on Ubuntu and Windows. See the [backend protocol](PROTOCOL.md) for the Rust/Python interface.

Wireglass is licensed under [GPL-3.0-or-later](LICENSE).
