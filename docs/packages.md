# Packages

The desktop app comes as an RPM and an AppImage. Building them needs what
[Build and run](../README.md#build-and-run) lists, with the page's dependencies installed
(`pnpm --dir web install`). Tauri's bundler writes the RPM itself, so `rpm-build` isn't needed.
The first build downloads what the bundler adds into `~/.cache/tauri`, so it needs a network
connection: Tauri's GStreamer plugin for the RPM, and AppImage's tools (AppRun, linuxdeploy and
its AppImage plugin). Later builds reuse them.

```bash
pnpm --dir web tauri build
```

This builds the page, then the app in release mode with the page embedded, then both packages:

- `target/release/bundle/rpm/Nektar-0.1.0-1.x86_64.rpm`
- `target/release/bundle/appimage/Nektar_0.1.0_amd64.AppImage`

To build only one, name it:

```bash
pnpm --dir web tauri build --bundles rpm
```

The version comes from `src-tauri/tauri.conf.json` (`version`). The package settings (targets,
icons, description, the files shipped with it) are in the same file, under `bundle`.

Install the RPM with dnf. It puts the app in `/usr/bin/nektar`, a menu entry in
`/usr/share/applications/`, its icons in `/usr/share/icons/hicolor/`, and the license files and
Tauri's GStreamer plugin in `/usr/lib/Nektar/`. It depends only on WebKitGTK (`webkit2gtk4.1`) and GTK 3.

```bash
sudo dnf install ./target/release/bundle/rpm/Nektar-0.1.0-1.x86_64.rpm
```

dnf skips a package whose version is already installed. To install a new build of the same
version, reinstall it:

```bash
sudo dnf reinstall ./target/release/bundle/rpm/Nektar-0.1.0-1.x86_64.rpm
```

The AppImage needs no install. Make it executable and run it.

```bash
chmod +x target/release/bundle/appimage/Nektar_0.1.0_amd64.AppImage
./target/release/bundle/appimage/Nektar_0.1.0_amd64.AppImage
```

## Windows

On Windows the app only opens on [another machine's server](remote-server.md#on-windows): it has
none of its own. Building it needs Rust, Node.js, pnpm and the Visual Studio C++ build tools. The
same `pnpm --dir web tauri build` writes an installer,
`target/release/bundle/nsis/Nektar_0.1.0_x64-setup.exe`; the first build downloads NSIS for it.
The installer isn't signed, so Windows may warn about it.

`src-tauri/tauri.windows.conf.json` has what differs from `tauri.conf.json` there. When the icon
changes, make `icons/icon.ico` again too: `pnpm --dir web tauri icon
src-tauri/icons/app-icon.png -o DIR` writes it to `DIR` among the others.

## FastFlowLM

FastFlowLM isn't bundled. Neither package includes it; install it separately, and the app finds
the `flm` command on `PATH`, in `~/.local/bin` or `~/bin` (or wherever `NEKTAR_FLM_BIN` names).
