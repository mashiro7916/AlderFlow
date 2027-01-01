# AlderFlow

[繁體中文](README.md) · **English** · [日本語](README.ja.md) · [Architecture](docs/ARCHITECTURE.md)

AlderFlow is a Windows x64 file manager built with Rust and GPUI. Browse two folders side by side, collect files from different locations in a basket, then move them together, create a ZIP, or drag them into a browser for upload.

[Install](#install) · [Everyday tasks](#everyday-tasks) · [Search and disk usage](#search-and-disk-usage) · [Settings and updates](#settings-and-updates) · [Shortcuts](#shortcuts) · [Build from source](#build-from-source)

## Install

| Windows x64 | Choose this if you want to… | Getting started |
| --- | --- | --- |
| [Download the stable installer](https://github.com/mashiro7916/AlderFlow/releases/latest/download/AlderFlow-Setup-x64.exe) | Create shortcuts or integrate with Windows | Run . Choose an installation folder, shortcuts and an integration mode, then click **安裝** (Install). |
| [Download the stable portable ZIP](https://github.com/mashiro7916/AlderFlow/releases/latest/download/AlderFlow-Portable-x64.zip) | Try the app or keep settings beside it | Extract the entire ZIP to a writable folder. Keep the  subfolder and run the outer . |

Stable [v0.18.0](https://github.com/mashiro7916/AlderFlow/releases/tag/v0.18.0) supports English, Japanese and Traditional Chinese. The **Frequent** file list debuted in [v0.18.1-dev.10](https://github.com/mashiro7916/AlderFlow/releases/tag/v0.18.1-dev.10). To try it, [switch to Development](#settings-and-updates) or choose the installer or portable ZIP from a **Pre-release** on the [Releases page](https://github.com/mashiro7916/AlderFlow/releases).

-  is for the in-app updater. GitHub's **Code → Download ZIP** contains the source code.
- If prompted about , install or repair the [Microsoft Visual C++ Redistributable for x64](https://aka.ms/vc14/vc_redist.x64.exe) and retry.
- The setup wizard uses Traditional Chinese. In the app, choose **設定 → 外觀 → 顯示語言 → English** (Settings → Appearance → Display language).

### Windows integration

The installer defaults to standalone mode. You can change individual options later under **Settings → Windows** and click **Apply**. Portable mode leaves Windows folder handling unchanged.

| Wizard option | Behavior |
| --- | --- |
| 獨立使用 · Standalone | Launch AlderFlow manually. Folders, drives and  keep their existing behavior. |
| 加強整合 · Enhanced | Adds the context menu command and  shortcut, and starts the tray app at sign-in. Double-clicking a folder still opens File Explorer. |
| 完整整合 · Full | Includes Enhanced, opens folders and drives in AlderFlow by default, and tries to take over newly opened File Explorer windows. |
| 自訂設定 · Custom | Choose features individually, including whether to select a file when opening its location. |

The top-level Windows 11 menu requires administrator approval to trust the menu package's dedicated certificate. Look under **Show more options** for the classic command. The tray app must be running for  and Explorer handoff. When you reveal a download in Chrome, Explorer may appear briefly. A reused Explorer window may stay open.

## Everyday tasks

### Organize two folders

1. Press  for two panes. Open the source on one side and the destination on the other. Each pane has its own tabs.
2. Drag a selection box or hold  and click individual items. Press  to copy or  to move them to the opposite pane.  switches panes.
3. Click a path segment to jump to an ancestor. To keep a subtree visible, right-click its root folder and choose **Folder tree → Pin to sidebar**. Turn on **Follow location** to track your current folder.

Press  to favorite the current folder. Image and video files can show thumbnails. Press  to preview supported pictures, text and code. If Windows blocks a move, right-click the file and choose **Check file locks** to identify the application and open its location in AlderFlow.

### Collect files from several locations

To send a quote from Downloads, photos from the desktop and drawings from a project folder, select the files at each location and press  or drag them onto **Basket** in the sidebar. Press  to open it.

- **Drag into another app.** Drag a file name for one item. For a batch, check the items and drag **Drag checked** or **Drag all** onto a compatible target, such as the Google Drive upload area in a browser. You can also drag directly from a file pane.
- **Copy, move or archive.** Choose a destination and select **Copy all**, **Move all** or **Create ZIP…**. **Checkboxes only affect dragging.** These three commands use the entire basket.

The basket holds paths. Removing an entry or clearing the list leaves the files in place. Quitting or restarting for an update clears the basket.

### Quick access → Frequent (Development)

Right-click one or more files and choose **Add to Frequent**. Pinned files stay at the top across restarts. Click a name to open the file or use the location button to reveal it. Unpinning leaves the file on disk and it can still appear in the ranking.

The lower section lists the **5 most used unpinned files** by default. In **Settings → Browsing → Quick access · Most used files**, choose 1–100. Set it to **0** to show only pinned files and skip reading Windows history.

AlderFlow reads the current account's Windows Jump Lists when you open Frequent. For each path, it takes the highest interaction count across lists and breaks ties by most recent interaction. Windows may retain moved or offline files and omit other activity. Counts can differ from the number of times you opened a file manually.

### Paste, rename and undo

| Action | Result |
| --- | --- |
| Press  in the destination | Copy or move files from the clipboard. An image, plain text, a recognized table or a single HTTP(S) URL becomes a PNG, TXT, CSV or URL shortcut respectively. |
| Select multiple items and press  | Replace text or add a prefix, suffix, modification date or sequence number. Preview the new names before applying. |
| Press  | Review the latest eligible operation. For an earlier operation, open **History** with , select the record and review the changes before confirming. |

History stays on this device for 30 days. Undo can skip conflicting, changed or unidentified items. Once you clear a record, you lose the ability to undo it through History.

## Search and disk usage

- **Search this folder.** Press  to find names in the current folder and its descendants.
- **Quick search.** Press . Choose a folder for a temporary search or use locations already scanned in Disk usage. Select Standard, Fuzzy or Regex mode. Click the star to save the query, scope and filters.

| Query | Finds |
| --- | --- |
|  | MP4 videos larger than 1 GB |
|  | Documents modified in the last seven days |
|  | Names such as  in Regex mode |

In **Disk usage**, choose a drive or add a folder and click **Start scan**. Use **Overview** for the distribution, **Browse** to drill into folders and **Cleanup** to find large files. Scan settings let you exclude or protect locations. Create a snapshot under **History** to compare space usage after a later scan. Snapshots store metadata and cannot restore file contents.

## Settings and updates

- **Appearance** controls language, system/light/dark themes, thumbnails and free space indicators.
- **Tabs & startup** controls session restore and whether new tabs use the current folder or a specific directory. Opening a location from another app reuses a matching tab when available.
- **Browsing** controls the view and sort order for new tabs, plus hidden items. Auto uses large icons for ordinary folders containing supported images or videos and Details elsewhere.

Go to **Settings → Version**, choose **Stable** or **Development**, then select **Check for updates**. Read the notes in your display language and confirm the download to restart with the new version. Choosing a channel alone leaves the current build in place.

**Only show newer versions** is on by default. To return from Development to an older Stable release, turn it off, choose Stable and check again. Before updating, finish background work and scans, close other AlderFlow windows and apply or discard pending Windows integration changes.

## Shortcuts

| Shortcut | Action |
| --- | --- |
|  /  | Open / close a tab |
|  /  | Next / previous tab |
|  /  | Enter a path / go up one level |
|  /  | Toggle folder favorite / hidden items |
|  | Copy full paths |
|  /  /  | Rename / create folder / preview |
|  /  | Toggle dual panes / switch panes |
|  /  | Copy / move to the opposite pane |
|  /  | Add to Basket / open Basket |
|  /  | Search this folder / Quick search |
|  /  | Review undo / open History |

## FAQ

**Why can't I open some archives?** AlderFlow creates ZIP files. Browsing and extracting ZIP and 7z archives requires a compatible Windows . Encrypted entries cannot be decrypted.

**How do I stop background operation or restore Windows settings?** Right-click the tray icon and exit AlderFlow to stop the resident process. To restore folder handling, use **Settings → Windows → Restore original settings**.

**How do I uninstall?** Use Windows **Installed apps** or  in the installation directory. Finish any needed undo operations first. Uninstall removes the account's installed profile under , including history and associated indexes and snapshots. For a portable copy, exit the app, back up any needed files under  and remove the extracted folder.

## Build from source

On Windows x64, install Git, stable Rust (), Visual Studio Build Tools with Desktop development with C++, the Windows SDK (,  and ), PowerShell 7 and the 64-bit .NET Framework 4.x compiler .



For the development branch, run M	README.md before building. A direct build stores its profile in . To package the installer and portable ZIP, run the following from the repository root. Outputs go to .



See [Architecture](docs/ARCHITECTURE.md) for startup, file operations, indexing, Windows integration and release mechanics.
