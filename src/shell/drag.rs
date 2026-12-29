//! Windows drag source for files leaving an AlderFlow window.
use super::file_drop_block;
use std::{mem, path::Path};
use windows::Win32::{
    Foundation::{HWND, POINT},
    System::{
        Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL},
        Ole::{CF_HDROP, DROPEFFECT_COPY},
    },
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, GetCapture, ReleaseCapture, VK_LBUTTON},
        Shell::{SHCreateDataObject, SHDoDragDrop},
        WindowsAndMessaging::{GA_ROOT, GetAncestor, GetCursorPos, IsWindow, WindowFromPoint},
    },
};

// Overlapping windows can be inside our client bounds. Both APIs use screen
// coordinates, including on monitors with different DPI.
pub(crate) fn over_other_window(owner: HWND) -> bool {
    let mut point = POINT::default();
    unsafe {
        if GetCursorPos(&mut point).is_err() {
            return false;
        }
        let hit = WindowFromPoint(point);
        !hit.is_invalid() && hit != owner && GetAncestor(hit, GA_ROOT) != owner
    }
}

fn data_object<'a>(paths: impl Iterator<Item = &'a Path>) -> Result<IDataObject, String> {
    // Supply paths directly, including selections spanning several directories.
    // Avoid opening files or reading cloud placeholders on the UI thread.
    let files = file_drop_block(paths)?;
    let data: IDataObject = unsafe { SHCreateDataObject(None, None, None) }
        .map_err(|e| crate::tf!("無法建立 Windows 拖曳物件：{e}", "Windows のドラッグ オブジェクトを作成できません。{e}", "Cannot create the Windows drag object. {e}"))?;
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    let medium = STGMEDIUM {
        tymed: format.tymed,
        u: STGMEDIUM_0 { hGlobal: files.0 },
        ..Default::default()
    };
    unsafe { data.SetData(&format, &medium, true) }
        .map_err(|e| crate::tf!("無法交付拖曳的檔案清單：{e}", "ドラッグするファイルの一覧を渡せません。{e}", "Cannot transfer the list of dragged files. {e}"))?;
    // Only a successful SetData with fRelease transfers ownership of the HGLOBAL.
    mem::forget(files);
    Ok(data)
}

/// Run on GPUI's OLE-initialized Windows foreground thread, outside its event
/// callback. SHDoDragDrop pumps a nested message loop until drop or Esc.
pub(crate) fn start<'a>(owner: HWND, paths: impl Iterator<Item = &'a Path>) -> Result<(), String> {
    unsafe {
        if !IsWindow(Some(owner)).as_bool() {
            return Ok(());
        }
        let capture = GetCapture();
        if capture == owner {
            ReleaseCapture().map_err(|e| crate::tf!("無法交接滑鼠拖曳：{e}", "マウスのドラッグ操作を引き渡せません。{e}", "Cannot transfer the drag operation. {e}"))?;
        } else if !capture.is_invalid() {
            return Ok(());
        }
    }
    let data = data_object(paths)?;
    // The mouse may already have been released while the task was queued.
    if unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } >= 0 {
        return Ok(());
    }
    // The Shell provides the drag source and handles cancellation. Uploads
    // are copy-only so external targets cannot request a move of originals.
    unsafe { SHDoDragDrop(Some(owner), &data, None, DROPEFFECT_COPY) }
        .map(|_| ())
        .map_err(|e| crate::tf!("無法拖曳到其他程式：{e}", "他のアプリにドラッグできません。{e}", "Cannot drag to another app. {e}"))
}
