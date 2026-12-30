//! One COM identity per registered folder. Both Shell service lookup paths
//! resolve to the same view, without retaining references back to the browser.

use super::super::timing::Trace;
use super::Target;
use std::sync::Arc;
use windows::{
    Win32::{
        Foundation::{
            E_FAIL, E_NOINTERFACE, E_NOTIMPL, E_POINTER, HWND, LPARAM, LRESULT, POINT, RECT, S_FALSE,
            SHANDLE_PTR, VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE, WPARAM,
        },
        System::{
            Com::{
                DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO, IDispatch, IDispatch_Impl, IServiceProvider,
                IServiceProvider_Impl, IStream, ITypeInfo,
            },
            Ole::{
                IOleWindow, IOleWindow_Impl, OLECMDEXECOPT, OLECMDF, OLECMDID, OLEMENUGROUPWIDTHS,
                READYSTATE, READYSTATE_COMPLETE,
            },
            Variant::VARIANT,
        },
        UI::{
            Controls::{LPFNSVADDPROPSHEETPAGE, TBBUTTON},
            Shell::{
                _SVGIO, Common::ITEMIDLIST, FOLDERSETTINGS, IFolderView, IFolderView_Impl,
                IFolderView2, IShellBrowser, IShellBrowser_Impl, IShellFolder, IShellView,
                IShellView_Impl, IWebBrowser_Impl, IWebBrowser2, IWebBrowser2_Impl,
                IWebBrowserApp_Impl, SHBindToObject, SID_STopLevelBrowser, SVSI_DESELECTOTHERS,
                SVSI_ENSUREVISIBLE, SVSI_FOCUSED, SVSI_SELECT,
            },
            WindowsAndMessaging::{HMENU, IsWindowVisible, MSG},
        },
    },
    core::{
        BOOL, BSTR, GUID, HRESULT, IUnknown, IUnknownImpl, Interface, PCWSTR, Ref, Result,
        implement,
    },
};

#[implement(IWebBrowser2, IServiceProvider, IShellBrowser, IShellView, IFolderView)]
struct FolderWindow {
    target: Arc<Target>,
}

pub(super) fn dispatch(target: Arc<Target>) -> IDispatch {
    let browser: IWebBrowser2 = FolderWindow { target }.into();
    browser.into()
}

// The Shell uses the typed COM interfaces. Do not expose general-purpose
// automation, navigation or control over the AlderFlow window.
macro_rules! unsupported {
    ($(fn $name:ident(&self $(, $ty:ty)*) -> Result<$ret:ty>;)*) => {
        $(fn $name(&self $(, _: $ty)*) -> Result<$ret> {
            Err(E_NOTIMPL.into())
        })*
    };
}

impl IDispatch_Impl for FolderWindow_Impl {
    fn GetTypeInfoCount(&self) -> Result<u32> {
        Ok(0)
    }

    unsupported! {
        fn GetTypeInfo(&self, u32, u32) -> Result<ITypeInfo>;
        fn GetIDsOfNames(&self, *const GUID, *const PCWSTR, u32, u32, *mut i32) -> Result<()>;
        fn Invoke(&self, i32, *const GUID, u32, DISPATCH_FLAGS, *const DISPPARAMS, *mut VARIANT, *mut EXCEPINFO, *mut u32) -> Result<()>;
    }
}

fn shell_interface(id: GUID) -> String {
    for (guid, name) in [
        (SID_STopLevelBrowser, "STopLevelBrowser"),
        (IShellBrowser::IID, "IShellBrowser"),
        (IShellView::IID, "IShellView"),
        (IFolderView::IID, "IFolderView"),
        (IFolderView2::IID, "IFolderView2"),
        (IServiceProvider::IID, "IServiceProvider"),
        (IOleWindow::IID, "IOleWindow"),
        (IUnknown::IID, "IUnknown"),
    ] {
        if id == guid {
            return name.into();
        }
    }
    format!("{id:?}")
}

impl IServiceProvider_Impl for FolderWindow_Impl {
    fn QueryService(
        &self,
        guidservice: *const GUID,
        riid: *const GUID,
        ppvobject: *mut *mut core::ffi::c_void,
    ) -> Result<()> {
        if ppvobject.is_null() {
            return Err(E_POINTER.into());
        }
        // COM requires a null output on failure, even for an unknown service.
        unsafe { ppvobject.write(std::ptr::null_mut()) };
        if guidservice.is_null() || riid.is_null() {
            return Err(E_POINTER.into());
        }
        let (service, iid) = unsafe { (*guidservice, *riid) };
        // The SDK aliases SID_SFolderView to IID_IFolderView and
        // SID_SShellBrowser to IID_IShellBrowser.
        let view = service == IFolderView::IID || service == IShellView::IID;
        let browser = service == SID_STopLevelBrowser || service == IShellBrowser::IID;
        let common = iid == IUnknown::IID || iid == IOleWindow::IID || iid == IServiceProvider::IID;
        let hr = if (view && (common || iid == IShellView::IID || iid == IFolderView::IID))
            || (browser && (common || iid == IShellBrowser::IID))
        {
            // QueryInterface returns an owning reference, as required by QueryService.
            unsafe { self.QueryInterface(&iid, ppvobject) }
        } else {
            E_NOINTERFACE
        };
        if view || browser || iid == IShellView::IID || iid == IFolderView::IID || iid == IFolderView2::IID {
            Trace::start("com").note(
                "query_service",
                format!(
                    "view={} service={} iid={} hr=0x{:08X}",
                    self.target.id, shell_interface(service), shell_interface(iid), hr.0,
                ),
            );
        }
        hr.ok()
    }
}

impl IWebBrowser_Impl for FolderWindow_Impl {
    fn Application(&self) -> Result<IDispatch> {
        Ok(self.to_interface::<IWebBrowser2>().into())
    }

    fn Document(&self) -> Result<IDispatch> {
        Trace::start("com").note("document", format!("view={}", self.target.id));
        Ok(self.to_interface::<IWebBrowser2>().into())
    }

    fn TopLevelContainer(&self) -> Result<VARIANT_BOOL> {
        Ok(VARIANT_TRUE)
    }

    fn LocationName(&self) -> Result<BSTR> {
        let path = self.target.folder();
        let name = path.file_name().unwrap_or_else(|| path.as_os_str());
        Ok(BSTR::from(name.to_string_lossy().as_ref()))
    }

    fn LocationURL(&self) -> Result<BSTR> {
        url::Url::from_directory_path(self.target.folder())
            .map(|url| BSTR::from(url.as_str()))
            .map_err(|_| E_FAIL.into())
    }

    fn Busy(&self) -> Result<VARIANT_BOOL> {
        Ok(VARIANT_FALSE)
    }

    unsupported! {
        fn GoBack(&self) -> Result<()>;
        fn GoForward(&self) -> Result<()>;
        fn GoHome(&self) -> Result<()>;
        fn GoSearch(&self) -> Result<()>;
        fn Navigate(&self, &BSTR, *const VARIANT, *const VARIANT, *const VARIANT, *const VARIANT) -> Result<()>;
        fn Refresh(&self) -> Result<()>;
        fn Refresh2(&self, *const VARIANT) -> Result<()>;
        fn Stop(&self) -> Result<()>;
        fn Parent(&self) -> Result<IDispatch>;
        fn Container(&self) -> Result<IDispatch>;
        fn Type(&self) -> Result<BSTR>;
        fn Left(&self) -> Result<i32>;
        fn SetLeft(&self, i32) -> Result<()>;
        fn Top(&self) -> Result<i32>;
        fn SetTop(&self, i32) -> Result<()>;
        fn Width(&self) -> Result<i32>;
        fn SetWidth(&self, i32) -> Result<()>;
        fn Height(&self) -> Result<i32>;
        fn SetHeight(&self, i32) -> Result<()>;
    }
}

impl IWebBrowserApp_Impl for FolderWindow_Impl {
    fn Name(&self) -> Result<BSTR> {
        Ok(BSTR::from("AlderFlow"))
    }

    fn HWND(&self) -> Result<SHANDLE_PTR> {
        Ok(SHANDLE_PTR(self.target.hwnd().0 as isize))
    }

    fn Visible(&self) -> Result<VARIANT_BOOL> {
        Ok(
            if unsafe { IsWindowVisible(self.target.hwnd()) }.as_bool() {
                VARIANT_TRUE
            } else {
                VARIANT_FALSE
            },
        )
    }

    unsupported! {
        fn Quit(&self) -> Result<()>;
        fn ClientToWindow(&self, *mut i32, *mut i32) -> Result<()>;
        fn PutProperty(&self, &BSTR, &VARIANT) -> Result<()>;
        fn GetProperty(&self, &BSTR) -> Result<VARIANT>;
        fn FullName(&self) -> Result<BSTR>;
        fn Path(&self) -> Result<BSTR>;
        fn SetVisible(&self, VARIANT_BOOL) -> Result<()>;
        fn StatusBar(&self) -> Result<VARIANT_BOOL>;
        fn SetStatusBar(&self, VARIANT_BOOL) -> Result<()>;
        fn StatusText(&self) -> Result<BSTR>;
        fn SetStatusText(&self, &BSTR) -> Result<()>;
        fn ToolBar(&self) -> Result<i32>;
        fn SetToolBar(&self, i32) -> Result<()>;
        fn MenuBar(&self) -> Result<VARIANT_BOOL>;
        fn SetMenuBar(&self, VARIANT_BOOL) -> Result<()>;
        fn FullScreen(&self) -> Result<VARIANT_BOOL>;
        fn SetFullScreen(&self, VARIANT_BOOL) -> Result<()>;
    }
}

impl IWebBrowser2_Impl for FolderWindow_Impl {
    fn ReadyState(&self) -> Result<READYSTATE> {
        Ok(READYSTATE_COMPLETE)
    }

    unsupported! {
        fn Navigate2(&self, *const VARIANT, *const VARIANT, *const VARIANT, *const VARIANT, *const VARIANT) -> Result<()>;
        fn QueryStatusWB(&self, OLECMDID) -> Result<OLECMDF>;
        fn ExecWB(&self, OLECMDID, OLECMDEXECOPT, *const VARIANT, *mut VARIANT) -> Result<()>;
        fn ShowBrowserBar(&self, *const VARIANT, *const VARIANT, *const VARIANT) -> Result<()>;
        fn Offline(&self) -> Result<VARIANT_BOOL>;
        fn SetOffline(&self, VARIANT_BOOL) -> Result<()>;
        fn Silent(&self) -> Result<VARIANT_BOOL>;
        fn SetSilent(&self, VARIANT_BOOL) -> Result<()>;
        fn RegisterAsBrowser(&self) -> Result<VARIANT_BOOL>;
        fn SetRegisterAsBrowser(&self, VARIANT_BOOL) -> Result<()>;
        fn RegisterAsDropTarget(&self) -> Result<VARIANT_BOOL>;
        fn SetRegisterAsDropTarget(&self, VARIANT_BOOL) -> Result<()>;
        fn TheaterMode(&self) -> Result<VARIANT_BOOL>;
        fn SetTheaterMode(&self, VARIANT_BOOL) -> Result<()>;
        fn AddressBar(&self) -> Result<VARIANT_BOOL>;
        fn SetAddressBar(&self, VARIANT_BOOL) -> Result<()>;
        fn Resizable(&self) -> Result<VARIANT_BOOL>;
        fn SetResizable(&self, VARIANT_BOOL) -> Result<()>;
    }
}

impl IOleWindow_Impl for FolderWindow_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(self.target.hwnd())
    }

    unsupported! {
        fn ContextSensitiveHelp(&self, BOOL) -> Result<()>;
    }
}

impl IShellBrowser_Impl for FolderWindow_Impl {
    fn QueryActiveShellView(&self) -> Result<IShellView> {
        Trace::start("com").note("active_view", format!("view={}", self.target.id));
        Ok(self.to_interface::<IShellView>())
    }

    unsupported! {
        fn InsertMenusSB(&self, HMENU, *mut OLEMENUGROUPWIDTHS) -> Result<()>;
        fn SetMenuSB(&self, HMENU, isize, HWND) -> Result<()>;
        fn RemoveMenusSB(&self, HMENU) -> Result<()>;
        fn SetStatusTextSB(&self, &PCWSTR) -> Result<()>;
        fn EnableModelessSB(&self, BOOL) -> Result<()>;
        fn TranslateAcceleratorSB(&self, *const MSG, u16) -> Result<()>;
        fn BrowseObject(&self, *const ITEMIDLIST, u32) -> Result<()>;
        fn GetViewStateStream(&self, u32) -> Result<IStream>;
        fn GetControlWindow(&self, u32) -> Result<HWND>;
        fn SendControlMsg(&self, u32, u32, WPARAM, LPARAM, *mut LRESULT) -> Result<()>;
        fn OnViewWindowActive(&self, Ref<IShellView>) -> Result<()>;
        fn SetToolbarItems(&self, *const TBBUTTON, u32, u32) -> Result<()>;
    }
}

impl IShellView_Impl for FolderWindow_Impl {
    fn TranslateAccelerator(&self, _pmsg: *const MSG) -> HRESULT {
        S_FALSE
    }

    fn SelectItem(&self, pidlitem: *const ITEMIDLIST, uflags: u32) -> Result<()> {
        self.target.select(pidlitem, uflags)
    }

    unsupported! {
        fn EnableModeless(&self, BOOL) -> Result<()>;
        fn UIActivate(&self, u32) -> Result<()>;
        fn Refresh(&self) -> Result<()>;
        fn CreateViewWindow(&self, Ref<IShellView>, *const FOLDERSETTINGS, Ref<IShellBrowser>, *const RECT) -> Result<HWND>;
        fn DestroyViewWindow(&self) -> Result<()>;
        fn GetCurrentInfo(&self) -> Result<FOLDERSETTINGS>;
        fn AddPropertySheetPages(&self, u32, LPFNSVADDPROPSHEETPAGE, LPARAM) -> Result<()>;
        fn SaveViewState(&self) -> Result<()>;
        fn GetItemObject(&self, &_SVGIO, *const GUID, *mut *mut core::ffi::c_void) -> Result<()>;
    }
}

impl IFolderView_Impl for FolderWindow_Impl {
    fn GetFolder(&self, riid: *const GUID, ppv: *mut *mut core::ffi::c_void) -> Result<()> {
        if ppv.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { ppv.write(std::ptr::null_mut()) };
        if riid.is_null() {
            return Err(E_POINTER.into());
        }
        if !self.target.live() {
            return Err(E_FAIL.into());
        }
        // Bind the registered absolute PIDL in this callback's COM apartment.
        let pidl = self.target.pidl.get().ok_or(E_FAIL)?.as_ptr().cast::<ITEMIDLIST>();
        unsafe { SHBindToObject::<_, _, IShellFolder>(None, pidl, None) }
            .and_then(|folder| unsafe { folder.query(riid, ppv).ok() })
            .inspect_err(|e| {
                Trace::start("com").note(
                    "get_folder_failed",
                    format!("view={} iid={:?} hr=0x{:08X}", self.target.id, unsafe { *riid }, e.code().0),
                );
            })
    }

    fn SelectAndPositionItems(
        &self,
        count: u32,
        children: *const *const ITEMIDLIST,
        _positions: *const POINT,
        flags: u32,
    ) -> Result<()> {
        // The UI accepts one reveal request. Never silently reduce a group
        // to its last member or claim to have moved or renamed an item.
        const REVEAL: u32 = (SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0
            | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0) as u32;
        let trace = Trace::start("com");
        let supported = count == 1 && flags & SVSI_SELECT.0 as u32 != 0 && flags & !REVEAL == 0;
        trace.note(
            "folder_select",
            format!("view={} count={count} flags=0x{flags:X} supported={supported}", self.target.id),
        );
        if !supported {
            return Err(E_NOTIMPL.into());
        }
        if children.is_null() {
            return Err(E_POINTER.into());
        }
        self.target.select(unsafe { *children }, flags)
    }

    unsupported! {
        fn GetCurrentViewMode(&self) -> Result<u32>;
        fn SetCurrentViewMode(&self, u32) -> Result<()>;
        fn Item(&self, i32) -> Result<*mut ITEMIDLIST>;
        fn ItemCount(&self, &_SVGIO) -> Result<i32>;
        fn Items(&self, &_SVGIO, *const GUID, *mut *mut core::ffi::c_void) -> Result<()>;
        fn GetSelectionMarkedItem(&self) -> Result<i32>;
        fn GetFocusedItem(&self) -> Result<i32>;
        fn GetItemPosition(&self, *const ITEMIDLIST) -> Result<POINT>;
        fn GetSpacing(&self, *mut POINT) -> Result<()>;
        fn GetDefaultSpacing(&self) -> Result<POINT>;
        fn GetAutoArrange(&self) -> Result<()>;
        fn SelectItem(&self, i32, u32) -> Result<()>;
    }
}
