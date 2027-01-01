# AlderFlow

**English** · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md)

AlderFlow is a dual-pane file manager for Windows x64, built with Rust and GPUI. Open two folders side by side, collect files from different locations in a basket, then move them together, create a ZIP, or drag them into a browser to upload.

[Install](#install) · [Everyday tasks](#everyday-tasks) · [Search and disk usage](#search-and-disk-usage) · [Settings and updates](#settings-and-updates) · [Shortcuts](#shortcuts) · [Build from source](#build-from-source)

## Install

| Windows x64 | Best for | Getting started |
| --- | --- | --- |
| [Download the installer](https://github.com/mashiro7916/AlderFlow/releases/latest/download/AlderFlow-Setup-x64.exe) | Shortcuts and Windows integration | Run `AlderFlow-Setup-x64.exe`. Choose a language, installation folder, shortcuts, and integration mode. Review your choices and select **Install**. |
| [Download the portable ZIP](https://github.com/mashiro7916/AlderFlow/releases/latest/download/AlderFlow-Portable-x64.zip) | Trying AlderFlow or keeping settings beside the app | Extract the entire ZIP to a writable folder. Keep the `app` subfolder in place and run the top-level `AlderFlow.exe`. |

Setup preselects a language based on your Windows display language. Choose **English**, **繁體中文**, or **日本語** on the first screen. Setup defaults to English for other languages. A new profile uses the language you select. Upgrades keep your saved preference. You can change the app language under **Settings → Appearance → Display language**.

- If Windows cannot load `VCRUNTIME140.dll`, install or repair the [Microsoft Visual C++ Redistributable for x64](https://aka.ms/vc14/vc_redist.x64.exe) and retry.
- Both downloads above point to the latest stable release. Find development builds under [Releases](https://github.com/mashiro7916/AlderFlow/releases) or [switch channels in the app](#settings-and-updates). GitHub’s **Code → Download ZIP** contains source code.

### Windows integration

Setup defaults to **Standalone**. You can change individual options later in **Settings → Windows**. Select **Apply** to save them. The portable version leaves Windows folder handling unchanged.

| Mode | What changes |
| --- | --- |
| Standalone | Open AlderFlow manually. Windows continues to handle folders, drives, and `Win + E`. |
| Enhanced | Adds a context menu command, opens AlderFlow with `Win + E`, and starts the tray app at sign-in. Double-clicking a folder still opens File Explorer. |
| Full integration | Includes Enhanced, opens folders and drives in AlderFlow by default, and tries to take over new File Explorer windows. |
| Custom | Choose individual features, including whether to select a file when opening its location. |

The top-level Windows 11 context menu requires administrator approval to trust the menu package’s certificate. The classic command appears under **Show more options**. Keep the tray app running for `Win + E` and Explorer handoff. When another app opens a file location, Explorer may briefly appear or reuse an existing window.

## Everyday tasks

### Organize two folders

1. Press `F9` for two panes. Open the source on one side and the destination on the other. Each pane has its own tabs.
2. Drag a selection box or hold `Ctrl` and click individual items. Press `F8` to copy or `F6` to move the selection to the opposite pane. Use `Tab` to switch panes.
3. Click a path segment to jump to a parent folder. To keep a subtree visible, right-click its root folder and choose **Folder tree → Pin to sidebar**. Turn on **Follow location** to track your current folder.

Press `Ctrl + D` to favorite the current folder. Image and video files can show thumbnails. Press `Space` to preview supported pictures, text, and code. If Windows blocks a move, right-click the file and choose **Check file locks** to identify the application and open its location in AlderFlow.

### Collect files from several locations

Suppose you need a quote from Downloads, photos from the desktop, and drawings from a project folder. Select the files at each location and press `Ctrl + B` or drag them onto **Basket** in the sidebar. Press `Ctrl + Shift + B` to open it.

- **Drag into another app.** Drag a file name for one item. For a batch, use **Drag checked** or **Drag all** and drop the files on a compatible target, such as Google Drive in a browser. You can also drag directly from a file pane.
- **Copy, move, or archive.** Choose a destination and select **Copy all**, **Move all**, or **Create ZIP…**. These commands use the entire basket. Checkboxes affect dragging only.

The basket holds paths. Removing an entry or clearing the list leaves the files in place. Quitting or restarting for an update clears the basket.

### Quick access → Frequent

Right-click files and choose **Add to Frequent**. Pinned files stay at the top across restarts. Click a name to open the file or use the location button to reveal it. Unpinning leaves the file on disk and it can still appear in the ranking.

The lower section shows the **five most used unpinned files** by default. Under **Settings → Browsing → Quick access · Most used files**, choose 1–100. Set it to **0** to show only pinned files and skip reading Windows history.

AlderFlow reads the current account’s Windows Jump Lists when you open Frequent. For each path, it takes the highest interaction count across lists and breaks ties by most recent interaction. Windows may retain moved or offline files and omit other activity, so counts can differ from the number of times you opened a file manually.

### Paste, rename, and undo

| Action | Result |
| --- | --- |
| Press `Ctrl + V` in the destination | Copy or move files from the clipboard. An image, plain text, a recognized table, or a single HTTP(S) URL becomes a PNG, TXT, CSV, or URL shortcut respectively. |
| Select multiple items and press `F2` | Replace text or add a prefix, suffix, modification date, or sequence number. Preview the new names before applying. |
| Press `Ctrl + Z` | Review the latest eligible operation. For an earlier operation, open **History** with `Ctrl + Shift + H`, select the record, and review the changes before confirming. |

History stays on this device for 30 days. Undo may skip conflicting, changed, or unidentified items. Clearing a record removes the option to undo that operation through History.

## Search and disk usage

- **Search this folder.** Type or press `Ctrl + F` to filter the current list by name or extension. Select **Include subfolders** and press `Enter` to search deeper. Press `Esc` to return to the original view.
- **Quick search.** Press `Ctrl + Shift + F`. Choose a folder for a temporary search or use locations already scanned in Disk usage. Select Standard, Fuzzy, or Regex mode. Click the star to save the query, scope, and filters.

| Query | Finds |
| --- | --- |
| `ext:mp4 size:>1GB` | MP4 videos larger than 1 GB |
| `type:document modified:7d` | Documents modified in the last seven days |
| `^report-[0-9]+\.pdf$` | Names such as `report-42.pdf` in Regex mode |

In **Disk usage**, choose a drive or add a folder and select **Start scan**. Use **Overview** for the distribution, **Browse** to drill into folders, and **Cleanup** to find large files. Scan settings let you exclude or protect locations. Create a snapshot under **History** to compare space usage after a later scan. Snapshots store metadata and cannot restore file contents.

## Settings and updates

- **Appearance** controls language, system/light/dark themes, thumbnails, and free space indicators.
- **Tabs & startup** controls session restore and whether new tabs use the current folder or a specific directory. Opening a location from another app reuses a matching tab when available.
- **Browsing** controls the view and sort order for new tabs, plus hidden items. Auto uses large icons for ordinary folders containing supported images or videos and Details elsewhere.

Go to **Settings → Version**, choose **Stable** or **Development**, then select **Check for updates**. Read the notes in your display language and confirm the download to restart with the new version. Choosing a channel alone leaves the current build in place.

**Only show newer versions** is on by default. To return from Development to an older stable release, turn it off, choose Stable, and check again. Before updating, finish background work and scans, close other AlderFlow windows, and apply or discard pending Windows integration changes.

## Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl + T` / `Ctrl + W` | Open / close a tab |
| `Ctrl + Tab` / `Ctrl + Shift + Tab` | Next / previous tab |
| `Ctrl + L` / `Alt + ↑` | Enter a path / go up one level |
| `Ctrl + D` / `Ctrl + H` | Toggle folder favorite / hidden items |
| `Ctrl + Shift + C` | Copy full paths |
| `F2` / `F7` / `Space` | Rename / create folder / preview |
| `F9` / `Tab` | Toggle dual panes / switch panes |
| `F8` / `F6` | Copy / move to the opposite pane |
| `Ctrl + B` / `Ctrl + Shift + B` | Add to Basket / open Basket |
| `Ctrl + F` / `Ctrl + Shift + F` | Search this folder / Quick search |
| `Ctrl + Z` / `Ctrl + Shift + H` | Review undo / open History |

## FAQ

**Why can’t I open some archives?** AlderFlow creates ZIP files. Browsing and extracting ZIP and 7z archives requires a compatible Windows `archiveint.dll`. Encrypted entries cannot be decrypted.

**How do I stop background operation or restore Windows settings?** Right-click the tray icon and exit AlderFlow to stop the resident process. To restore folder handling, use **Settings → Windows → Restore original settings**.

**How do I uninstall?** Use Windows **Installed apps** or run `Uninstall.exe` in the installation directory. Finish any needed undo operations first. Uninstall removes the account’s installed profile under `%LOCALAPPDATA%\AlderFlow`, including history, associated indexes, and snapshots. For a portable copy, exit the app, back up any needed files under `Data`, and remove the extracted folder.

## Build from source

On Windows x64, install Git, stable Rust (`x86_64-pc-windows-msvc`), Visual Studio Build Tools with Desktop development with C++, the Windows SDK (`rc.exe`, `makeappx.exe`, and `signtool.exe`), PowerShell 7, and the 64-bit .NET Framework 4.x compiler `csc.exe`.

```powershell
git clone https://github.com/mashiro7916/AlderFlow.git
Set-Location .\AlderFlow
cargo build --release --locked --target-dir .\target
.\target\release\alderflow.exe
```

For the development branch, run `git switch develop` before building. A direct build stores its profile in `%LOCALAPPDATA%\AlderFlowDev`. To package the installer and portable ZIP, run the following from the repository root. Outputs go to `發佈版`.

```powershell
pwsh -NoProfile -File .\distribution\package.ps1 -BaseDir "$PWD"
```
