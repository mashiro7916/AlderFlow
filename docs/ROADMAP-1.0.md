# AlderFlow 1.0 release plan

This roadmap tracks the path from the 0.20 series to the first public 1.0 release for Windows x64. It is a plan, not a list of shipped changes. Version headings below are milestones. The develop workflow assigns its own prerelease numbers.

## Release goals

- Keep user files safe through delays, retries, interrupted operations, and undo.
- Keep ordinary copy, cut, paste, and move operations direct. Explain conflicts and skipped items at the point of use.
- Make installed and portable releases predictable across updates, including on machines with no development tools.
- Keep the two panes, basket, folder tree, workspace layouts, and search familiar to Windows users.

Large new features are on hold until the core is ready. Keep duplicate analysis disabled in normal builds and preserve its code. Defer AI classification, cloud accounts, plug-ins, new preview formats, FTP/SFTP, and additional themes.

## Architecture

Keep Rust, GPUI, Windows Shell operations, SQLite, NTFS incremental indexing, the Windows launcher, and the installer. Preserve separate profiles for installed, local, and portable copies. Use the existing cancellable directory loads and virtualized file lists.

Move ownership of shared state out of individual Browser windows in stages.

| Scope | Responsibility |
| --- | --- |
| Application and active profile | File operations, history, settings, indexing, Windows integration, updates |
| Window | Pane visibility, tabs, basket, current selection, dialogs, focus and presentation |
| Tab | Location, sorting, layout, navigation history, filters and scroll position |
| Background workers | I/O, shell calls, thumbnails, scanning and search. Return progress and results to the correct window. |

## 0.21.0 — File operation safety

Treat changes to the intended source or unexpected contents in an undo target as release blockers.

1. Capture source identity when work is requested. Include volume, file ID, creation time, last write time, and size where supported. Keep that identity on retry. Check it again before execution. Skip replacements or ambiguous items with a useful reason.
2. Preserve the identity of the intended destination and guard the gap between selection and execution. A temporary file lock must not silently redirect a retry to another file.
3. Capture results at item completion. Undo must not recycle subsequent edits, replacements, or files added by another application. A directory without proven contents is unsafe for whole-tree undo. Keep existing overwrite and merge protections.
4. Respect allowed effects for external drops. Default to copy where the source permissions are unknown. Preview and execution must agree. Preserve native internal drag behavior.
5. Serialize file work across browser windows in the same running profile. Keep a single authoritative history and propagate changes, including clearing history, to all open windows. Keep progress and completion associated with the initiating window.

**Exit criteria.** Replacing a queued source with a same-named file leaves the replacement untouched. Changes made while another item is copying survive undo. Clearing history in one window does not leave stale undo actions in another. A copy-only external drop cannot remove the original.

## 0.22.0 — Shared state and recovery

- Extend the shared file service to coordinate scheduling with indexing across windows. Keep unrelated drives responsive.
- Centralize saved preferences and favorites. Avoid overwriting changes made by another window. Separate window layout persistence from shared preferences.
- Distinguish a missing settings file from a damaged one. Preserve the original on load failure and offer a recovery path.
- Track tags through supported identity changes and avoid attaching them to unrelated files that reuse a path.

## 0.23.0 — Search and disk usage

- Preserve the last known index for offline drives and unreadable subtrees. Mark stale locations explicitly. Exclude unknown changes from capacity comparisons.
- Honor cancellation before commit. Once a change commits, report its actual result and distinguish database compaction from deletion.
- Move large folder filters off the UI thread. Cancel stale results, reuse previous matches, and bound memory use.
- Index paths for live updates and update affected parents incrementally. Compact accumulated changes before they become expensive.

## 0.24.0 — Interface and interaction

- Keep common file actions in the toolbar and secondary commands in menus. Keep Files, Quick search, and Disk usage as the primary destinations. Make the active pane and transfer destination clear.
- Use one selection for basket drag, ZIP, copy, and move. Show the selected count in each action. Disable actions on an empty selection.
- Surface progress, source, destination, failures, retry, and undo consistently across views. Show pause and cancel only while meaningful.
- Support keyboard navigation in menus and dialogs, visible focus, Tab and Shift+Tab, arrows, Enter, Escape, Space, and Shift+F10. Keep menu keystrokes from activating the file list.
- Share buttons, switches, dialogs, progress, empty states, and tooltips. Start with a 4 px grid, 14 px body, 12–13 px secondary text, 30–34 px rows, and 32–36 px toolbar controls. Preserve light and dark theme roles.

## 0.25.0 — Languages and scaling

Support Traditional Chinese, Japanese, and English through setup, portable welcome, folder creation, shell commands, errors, undo, and uninstall warnings. Centralize translated strings and measure content before truncating. Make the consequences of clearing data understandable in each language.

## 0.26.0 — Installation and updates

- Keep the old release until the new window or tray host reports successful initialization. Recover from startup failure and timeouts. Define how the launcher, menu helper, and uninstaller receive compatible updates.
- Use one ownership rule for current and legacy integration paths. Restore owned Windows settings before removing executables. Keep other profiles intact.
- Retain certificate ownership records across signing changes until the matching managed certificate can be removed safely.
- Roll back registry version metadata as well as binaries when installation fails.

## 0.99.0 — Release candidate

Freeze features. Make automated checks a prerequisite for publishing. Collect results for the following scenarios before the 1.0 decision.

| Area | Candidate coverage |
| --- | --- |
| Platforms | Windows 10 and 11 x64, 1366×768 through 4K, 100–200% scaling, all three languages, light, dark and system appearance |
| Storage | SSD, HDD, removable and network volumes, disconnected drives, cloud placeholders, long paths, Unicode and emoji |
| File safety | Large batches, collisions, locked files, same-name replacements, partial failures, multiple windows, retry, cancel and undo |
| Distribution | Clean install, upgrade, uninstall, portable move, missing runtime, interrupted update, startup rollback and channel changes |
| Integration | Windows 11 context menu, Win+E, Chrome reveal, sign-in, tray exit, external drop, and browser upload |

Suggested targets for a reference local SSD machine are a usable cold launch in 1 s, resident activation feedback in 300 ms, local navigation feedback in 100 ms, filtering 100,000 rows in 150 ms, scrolling near 60 FPS, immediate cancellation acknowledgement, and near-zero idle CPU usage. Record hardware and separate slower storage results. These are targets, not measurements.

## 1.0.0 — Public release

Resolve outstanding file safety, recovery, and installation blockers. Publish the installer and portable ZIP with compatible update assets, localized release notes, supported environments, known limitations, and recovery instructions. Use the existing major release label only when approving the 1.0 release PR.
