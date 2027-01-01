# AlderFlow architecture

[繁體中文](../README.zh-TW.md) · [English](../README.md) · [日本語](../README.ja.md)

AlderFlow is a Windows x64 desktop application. A Rust executable hosts the GPUI interface, routes Windows requests and coordinates background work. The installer, portable launcher and optional Explorer extension have separate entry points. The same core executable runs in each distribution.

This guide follows the  source tree. It includes [Frequent](#frequent-files), introduced in [v0.18.1-dev.10](https://github.com/mashiro7916/AlderFlow/releases/tag/v0.18.1-dev.10). The feature set of a particular build is recorded in its [release notes](https://github.com/mashiro7916/AlderFlow/releases).

[Startup](#startup-and-window-routing) · [Window state](#window-state-and-navigation) · [File operations](#file-operations-and-undo) · [Search and indexing](#search-and-disk-usage) · [Storage](#profiles-and-storage) · [Releases](#build-and-release-pipeline)

## System map



The arrows show control or data access. The integration host and the GPUI windows normally live in the same process. The launcher and update helper run as separate processes. File operations and scans run on workers inside the application.

## Startup and window routing

1. The [packaged launcher](../distribution/launcher.rs) checks the Visual C++ runtime through [runtime.rs](../distribution/runtime.rs). It forwards arguments to the inner executable. Portable startup also explains where the app will store data. A direct Cargo build enters the core without this launcher.
2. [main.rs](../src/main.rs) calls  first. The update helper can replace the old executable without acquiring the normal instance lock or starting another tray host.
3. [integration.rs](../src/integration.rs) handles normal startup, profile selection, command-line paths and integration commands. Inputs include ,  and . Shortcut handling resolves the target without running the shortcut's arguments.
4. [host.rs](../src/integration/host.rs) coordinates instances using a session-local mutex keyed by executable path and a hidden Win32 window. A second launch can send a navigation request through . The host checks the sender, payload size and paths before forwarding an event to GPUI.
5. [integration_ui.rs](../src/ui/integration_ui.rs) routes the request to an available browser window. An existing regular tab for the same location can be reused. Otherwise the app opens a tab or creates a window. When a resident feature is enabled, the tray host can keep running after the final window closes.

### Windows integration boundaries

| Component | Responsibility |
| --- | --- |
| [Registry integration](../src/integration/reg.rs) | Saves original per-user registry values, applies folder and drive verbs and login settings, and checks ownership before restoration. |
| [Menu integration](../src/integration/menu.rs) and [MenuBridge.cs](../distribution/MenuBridge.cs) | Coordinate registration of the signed Windows 11 menu package. Classic context menu verbs provide a separate entry point. |
| [Explorer command](../context-menu/command.rs) and [menu launcher](../context-menu/launcher.rs) | Provide the Explorer command and route selected items to AlderFlow. |
| [Explorer handoff](../src/integration/redirect.rs) | Inspects newly opened foreground Explorer windows and requests navigation in AlderFlow. The original view must still match after AlderFlow acknowledges the destination before closure is requested. |

Handoff can briefly expose an Explorer window. Reused windows, ambiguous selections, focus changes or timeouts can leave it open. Portable mode does not register Windows integration.

## Window state and navigation

[Browser](../src/ui.rs) is the GPUI entity for a window. It owns two [panes](../src/ui/tabs.rs), the active side, preferences, dialogs, the basket, thumbnail cache, file queue and disk analysis panel. Switching to a single pane changes visibility. Each pane keeps its own tabs.

| State | Owner | Lifetime |
| --- | --- | --- |
| Path, back/forward history, selection, sort, layout, scroll position and archive cache |  | One tab |
| Current tab and tab order |  | One side of a window |
| Basket, jobs, open dialogs and current results |  | One window |
| Restorable tabs, folder favorites, pinned files, tree preferences and settings | [Session](../src/ui/session.rs) | Saved profile |
| Display language | [Language](../src/language.rs) | Process-wide choice persisted in preferences |

[View composition](../src/ui/view.rs) builds the sidebar, toolbar, panes and overlays. [Keyboard bindings](../src/ui/commands/keyboard.rs) and the [context menu](../src/ui/view/context_menu.rs) share the  vocabulary. [commands.rs](../src/ui/commands.rs) decides which commands are available and dispatches them. A menu item that relies on a selected file must also handle an empty selection or a virtual archive row.

### Loading a folder

[Navigation](../src/ui/commands/navigation.rs) changes the destination and resets the tab's transient state. [directories.rs](../src/ui/directories.rs) cancels the previous request, dispatches listing and sorting to a background task, then applies the result only if both the tab ID and request token still match. This prevents a slow listing from overwriting a newer navigation.

- The [listing adapter](../src/ui/archive_ui.rs) chooses between [filesystem entries](../src/model.rs) and [archive entries](../src/archive.rs). Paths inside ZIP or 7z files represent virtual rows. They stay out of native file drags, the Shell clipboard and filesystem watches.
- [Directory watches](../src/shell/watch.rs) follow visible filesystem tabs. A folder search needs recursive notifications. A refresh can wait for an active selection gesture or file operation to finish.
- [Thumbnail workers](../src/ui/thumbnails.rs) ask the [Windows Shell](../src/ui/thumbnails/native.rs) for images. The cache key includes path, modification time, file size and requested edge length. The bounded queue deduplicates requests and prioritizes recently drawn rows.

## File operations and undo



[Jobs](../src/ui/jobs.rs) queues file work in order. A separate analysis slot can overlap file work on disjoint known drive letters. Unknown paths and network locations are treated conservatively when scheduling conflicting work. The [file worker](../src/ui/file_worker.rs) owns the journal for its queue. Completion updates status and history, removes successfully moved basket paths, refreshes current tabs and invalidates inactive tabs.

| Operation | Entry point and boundary |
| --- | --- |
| Copy, move, rename, create and recycle | [shell.rs](../src/shell.rs) uses Windows Shell operations and [progress callbacks](../src/shell/file_progress.rs). [batch.rs](../src/shell/batch.rs) handles rename batches. |
| Paste | [smart_paste.rs](../src/ui/smart_paste.rs) reads the clipboard on an explicit paste command. Native paths enter the file queue. [paste_file.rs](../src/shell/paste_file.rs) writes an owned snapshot of image, text, table or URL data. |
| Archive operations | [archive.rs](../src/archive.rs) coordinates readers and extraction. [basket_zip.rs](../src/archive/basket_zip.rs) handles ZIP creation across source locations. |
| File locks | [locks.rs](../src/shell/locks.rs) queries Windows Restart Manager. [lock_panel.rs](../src/ui/lock_panel.rs) discards stale results when the dialog changes. |

[History](../src/history.rs) stores per-item effects, paths and identity metadata. Records expire after 30 days. [Undo](../src/history/undo.rs) checks the current item and relevant descendants before restoring an original location, recycling an unchanged new item or attempting [Recycle Bin recovery](../src/history/restore_bin.rs). Conflicting or changed items may be skipped. Clearing history removes the records and their undo information.

### Basket and external drag

The [basket](../src/ui/view/basket_view.rs) retains paths for the current window. Checkboxes select the drag payload. Copy all, Move all and Create ZIP use the entire basket. The [drag controller](../src/ui/view/drag_drop.rs) distinguishes internal drops from a pointer crossing into another window. To start an external drag, [drag.rs](../src/shell/drag.rs) builds a Windows  with  and calls  on the OLE-initialized foreground thread. The source offers copy only. The receiving application handles any upload.

### Frequent files

[Frequent](../src/ui/view/frequent_view.rs) combines two sources with separate lifetimes.

1. Manual pins are UTF-16 paths in . [SavedFiles](../src/ui/frequent.rs) keeps their display order and a normalized path set. The browser's folder favorites remain a separate collection.
2. Opening the list with a nonzero limit starts a dedicated COM thread. [shell/frequent.rs](../src/shell/frequent.rs) reads snapshots of the current account's  files, opens the compound storage in memory and parses supported  records. It uses stored Shell Link attributes to filter folders and falls back to the extension when attributes are unavailable. It does not open the target files.
3. For each normalized path, the highest interaction count wins. Ties favor a more recent timestamp, then path order. Pinned files can show their count but are excluded before applying the automatic limit. The default is five. A limit of zero skips the Windows history read.
4. The dialog owns the ranking. Only the matching request can replace its loading state. Closing and reopening the dialog creates a new request. Missing or unreadable history leaves manual pins usable.

Jump Lists are maintained by Windows and individual applications. They can omit activity or retain stale paths. The interaction count cannot distinguish every manual open from other activity. It is independent of AlderFlow's undo journal.

## Search and disk usage

| User action | Data source | Execution path |
| --- | --- | --- |
| Search this folder,  | Current folder and descendants | [model.rs](../src/model.rs) performs a recursive name search, capped at 10,000 results. |
| Quick search,  | Temporary scope or indexed catalog with live changes | [search_controller.rs](../src/ui/search_controller.rs) selects a source. [fast_search.rs](../src/space/fast_search.rs) narrows candidates and evaluates the query. |
| Disk usage | Selected scan roots, metadata and retained revisions | [SpacePanel](../src/ui/space_app.rs) sends work to the [analysis worker](../src/ui/space_app/worker.rs) and displays progress, totals and changes. |



- **Scanning.** [scan.rs](../src/space/scan.rs) collects metadata. The [NTFS path](../src/space/scan/ntfs.rs) can reuse USN change data when the prior scope, index and checkpoint agree. Otherwise the scanner falls back to reading the affected scope again.
- **Aggregation.** [Catalog](../src/space.rs) separates raw rows from parent/child relationships and totals. Logical file sizes and allocated bytes are distinct. Identifiable hard links contribute once to allocated space.
- **Persistence.** [db.rs](../src/space/db.rs) stores row lifetimes in , catalog state in  and snapshot revisions in . The catalog is saved before advancing the NTFS checkpoint. Snapshots preserve metadata for comparison and contain no backup of file contents.
- **Search.** [search_data.rs](../src/space/search_data.rs) shares immutable catalog data and overlays live changes. [Catch-up](../src/space/scan/search_catchup.rs) and [watching](../src/space/scan/search_watch.rs) feed updates. A lazy name index uses character and character-pair postings to find candidates. Matching still evaluates the full query.
- **Cleanup.** [cleanup.rs](../src/ui/space_app/cleanup.rs) checks eligibility before handing work to the file queue. A temporary or live-only search result cannot by itself authorize cleanup. Protected, online-only, hard-linked or unidentified items may be excluded.

The [duplicate-analysis feature](../Cargo.toml) is opt-in. The normal release build leaves the comparison workspace hidden. Its [comparison code](../src/media_compare.rs) remains in the tree.

## Profiles and storage

[storage.rs](../src/storage.rs) reads marker files next to the **inner executable**. A profile describes where state is stored. An update channel describes which release the updater looks for. For example, an installed copy can switch to Development while continuing to use its installed profile.

| Layout | Marker | Profile directory | Device-specific directory |
| --- | --- | --- | --- |
| Installed |  |  | Same as profile |
| Local executable | Neither marker |  | Same as profile |
| Portable |  |  beside the outer launcher |  |

A portable device scope incorporates machine, account and volume information. [Session restoration](../src/ui/session.rs) can rebase navigation paths when the volume identity matches. Undo records and indexes stay tied to their original device scope. An invalid installation marker or unwritable portable location can stop startup.

| Data | Purpose |
| --- | --- |
|  | Preferences, tabs, folder favorites, pinned files and tree settings. Paths are encoded as UTF-16 units where the session needs to preserve Windows names. |
|  | Scan roots, exclusions, protection rules, search presets and index location settings. |
|  | Per-operation effects used by History and Undo. |
|  | Versioned catalog and snapshot metadata in the default index directory. |
|  | NTFS change checkpoint for incremental scans. It has no undo function. |

Configured index locations can differ from the default. A custom location is an index parent, separate from the folders selected for scanning. The installed [uninstaller](../distribution/Uninstall.cs) handles profile cleanup and recognized generated index data. File paths and names can appear in saved state, including portable data.

## Build and release pipeline

The [build instructions](../README.md#build-from-source) target Windows x64 MSVC. [build.rs](../build.rs) generates the icon, builds the [context menu package](../context-menu/build.ps1) and prepares the settings bridge. [package.ps1](../distribution/package.ps1) compiles the launcher, [installer](../distribution/Setup.cs), [wizard](../distribution/Wizard.cs) and uninstaller.

| Published asset | Contents or role |
| --- | --- |
|  | Installer with the launcher, core, uninstaller, menu package and certificate. |
|  | Outer launcher,  and . |
|  | Core executable consumed by the in-app updater. |

The [release workflow](../.github/workflows/release.yml) prepares a version, builds Windows artifacts and generates release notes. Publication waits for the artifacts and notes.

| Trigger | Version source | Release notes |
| --- | --- | --- |
| Push to  | Next patch of the latest stable tag plus . Cargo versions are stamped on the runner. | Commit messages in that push. |
| Merged PR to  | Exactly one ,  or  label. The [version script](../.github/scripts/release_version.py) updates Cargo.toml and Cargo.lock and pushes the version commit and tag atomically. | The merged PR's  section. |
| Manually pushed stable tag |  must match the package version in the tagged source. | The generator supplies a localized fallback without a PR or push message source. |

A push to  without a matching merged PR or version label skips the automatic bump. Conflicting version labels stop it. A local build from  can display a different version from the corresponding prerelease because the preview stamp only exists on the GitHub runner.

The [notes generator](../.github/scripts/release_notes.py) recognizes ,  and . It translates missing languages on the runner when source text is available. Release pages contain three language sections. The app selects one according to [the display language](../src/language.rs).

### In-app update sequence

1. [Version settings](../src/ui/view/version.rs) asks [github.rs](../src/update/github.rs) for the latest stable release or a matching development prerelease. The client uses the GitHub repository ID and compares semantic versions. Older versions require an explicit channel switch with the newer-only filter disabled.
2. The user accepts the offer. Pending work, another AlderFlow window, active indexing or unapplied integration changes can block the update. The client checks the asset name, size and SHA-256 digest against GitHub metadata.
3. [update.rs](../src/update.rs) stages the download beside the core and launches a copy of the running executable as a helper. The helper waits for the original process to exit, replaces the core and starts the new version. It attempts rollback if launching the replacement fails.
4. The outer launcher, uninstaller, profile and layout markers stay in place. Window-only state such as the basket ends with the old process.
