---
title: Installation
description: Download and install Bus Channel Strip VST3/CLAP plugin on Windows, macOS, and Linux.
---

## Download Pre-Built Binaries

The current build is the **v2.0.0-beta.3** [pre-release](https://github.com/fsecada01/bus_channel_strip/releases/tag/v2.0.0-beta.3). The [latest stable release](https://github.com/fsecada01/bus_channel_strip/releases/latest) is still v1.0.0, so GitHub's "latest" link does not point at the beta.

| Platform | Installer | Manual archive |
|----------|-----------|----------------|
| Windows | `Bus-Channel-Strip-windows.msi` | `Bus-Channel-Strip-windows.zip` |
| macOS Apple Silicon | `Bus-Channel-Strip-macos-arm64.pkg` | `Bus-Channel-Strip-macos-arm64.tar.gz` |
| macOS Intel | `Bus-Channel-Strip-macos-intel.pkg` | `Bus-Channel-Strip-macos-intel.tar.gz` |
| Linux | — | `Bus-Channel-Strip-linux.tar.gz` |

Every build includes the GUI and both plugin formats (VST3 and CLAP). The Windows and macOS installers copy both formats into the system plugin folders listed below, so they ask for administrator rights.

On Windows, close your DAW before you run the installer. It shows where the plugins will go and then whether it finished. Running a newer installer over an older one replaces it. **To go back to an earlier build,** first uninstall Bus Channel Strip in **Settings → Apps → Installed apps**, then run the older installer.

:::caution[The beta builds are unsigned]
Code signing is not set up yet, so your operating system will warn you the first time.

- **Windows:** SmartScreen may show "Windows protected your PC". Choose **More info**, then **Run anyway**.
- **macOS `.pkg`:** if Gatekeeper refuses to open it, right-click the file and choose **Open**, or go to **System Settings → Privacy & Security** and choose **Open Anyway**.
- **macOS `.tar.gz`:** after extracting, remove the quarantine flag so your DAW can load the plugins: `xattr -dr com.apple.quarantine Bus-Channel-Strip.vst3 Bus-Channel-Strip.clap`
:::

---

## Plugin Directories

### Windows

**VST3:**
```
C:\Program Files\Common Files\VST3\Bus-Channel-Strip.vst3\
```

**CLAP:**
```
C:\Program Files\Common Files\CLAP\Bus-Channel-Strip.clap
```

Using the `just install` recipe (requires admin terminal for CLAP):
```powershell
just install
```

### macOS

The `.pkg` installer installs system-wide, to `/Library/Audio/Plug-Ins/VST3/` and `/Library/Audio/Plug-Ins/CLAP/`. For a manual install from the `.tar.gz`, use the per-user folders:

**VST3:**
```
~/Library/Audio/Plug-Ins/VST3/
```

**CLAP:**
```
~/Library/Audio/Plug-Ins/CLAP/
```

### Linux

**VST3 (user):**
```
~/.vst3/
```

**VST3 (system-wide):**
```
/usr/lib/vst3/
```

**CLAP:**
```
~/.clap/
```

After installing, rescan plugins in your DAW. In Reaper: `Options → Preferences → Plug-ins → VST → Re-scan`.

---

## Build From Source

### Requirements

| Dependency | Notes |
|------------|-------|
| **Rust nightly** | `rustup toolchain install nightly` — required by vizia-plug |
| **LLVM/Clang 19+** | Windows only, required for Skia/bindgen |
| **Visual Studio Build Tools 2022** | Windows only, C++ FFI compilation. The newer Visual Studio 2026 toolset (MSVC 14.5x) rejects Clang older than 22 (error `STL1000`), so stay on the 2022 build tools unless you have LLVM 22+ |
| **clang / gcc** | Linux, for C++ FFI |

### Build Commands

```bash
# Fast type-check (no codegen)
just check

# Production bundle: VST3 + CLAP with GUI
just bundle

# Bundle + install to system plugin directories
just deploy

# Quality gate (fmt + lint + test)
just qa
```

**Windows — manual command:**

```cmd
set LLVM_HOME=C:\Program Files\LLVM
set LIBCLANG_PATH=C:\Program Files\LLVM\bin
cargo +nightly run --package xtask -- bundle bus_channel_strip --release ^
  --features "api5500,buttercomp2,pultec,transformer,punch,dynamic_eq,gui"
```

Output bundles land in `target/bundled/`.

### Feature Flags

| Flag | Description |
|------|-------------|
| `api5500` | API5500 EQ module |
| `buttercomp2` | ButterComp2 compressor (includes C++ FFI compilation) |
| `pultec` | Pultec EQ module |
| `transformer` | Transformer module |
| `punch` | Punch clipper + transient shaper |
| `dynamic_eq` | 4-band Dynamic EQ with spectral analyzer |
| `haas` | Haas stereo widener |
| `sheen` | Sheen master-end polish stage |
| `gui` | vizia-plug GUI (requires nightly Rust + LLVM on Windows) |

All features are enabled by default except `gui`. Build without GUI for headless/CI environments:

```bash
cargo build --features "api5500,buttercomp2,pultec,transformer,punch,dynamic_eq"
```

---

## DAW Compatibility

:::note[What has been tested]
Bus Channel Strip is developed and tested in **Reaper on Windows**. That is the only host and platform it has been tried in hands-on. VST3 and CLAP are standard formats, so other hosts that load them are expected to work, but none of them has been tested yet. If you try it in another host, please [open an issue](https://github.com/fsecada01/bus_channel_strip/issues) with the host, its version, your OS and what you found, whether it worked or not.
:::

| DAW | VST3 | CLAP | Status | Notes |
|-----|------|------|--------|-------|
| **Reaper** | ✓ | ✓ | Tested (Windows) | Development and test host |
| **Bitwig Studio** | ✓ | ✓ | Not yet tested | Loads both formats natively |
| **Cubase** | ✓ | — | Not yet tested | VST3 native |
| **FL Studio** | ✓ | Check host | Not yet tested | VST3 support |
| **Ableton Live** | ✓ | Check host | Not yet tested | VST3 support |
| **Pro Tools** | — | — | Cannot load this plugin | AAX only, so it cannot load VST3 or CLAP plugins |
| **Logic Pro** | — | — | Cannot load this plugin | AU only, so it cannot load VST3 or CLAP plugins |

The VST3 and CLAP columns say whether the host itself can load that format, as far as the host's own documentation states. CLAP support in hosts is changing, so "Check host" means to look at your host's current documentation. A tick there is not a promise that this plugin has been tried.
