//! Stateless Windows 11 Explorer command hosted in a packaged COM surrogate.
//! Build this file as a standalone Windows cdylib, independent of GPUI.

use std::ffi::{c_void, OsString};
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::process::Command;
use std::ptr::{null_mut, write};
use std::sync::atomic::{AtomicU32, Ordering};

type Hr = i32;
type Out = *mut *mut c_void;
const S_OK: Hr = 0;
const S_FALSE: Hr = 1;
const E_NOTIMPL: Hr = 0x80004001u32 as Hr;
const E_NOINTERFACE: Hr = 0x80004002u32 as Hr;
const E_POINTER: Hr = 0x80004003u32 as Hr;
const E_FAIL: Hr = 0x80004005u32 as Hr;
const E_OUTOFMEMORY: Hr = 0x8007000eu32 as Hr;
const E_INVALIDARG: Hr = 0x80070057u32 as Hr;
const CLASS_E_NOAGGREGATION: Hr = 0x80040110u32 as Hr;
const CLASS_E_CLASSNOTAVAILABLE: Hr = 0x80040111u32 as Hr;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct Guid(u32, u16, u16, [u8; 8]);

const CLSID: Guid = Guid(
    0x6b98ab45,
    0x260c,
    0x4a84,
    [0xb1, 0x2d, 0x7e, 0x24, 0xf2, 0x64, 0x0b, 0x83],
);
const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_FACTORY: Guid = Guid(1, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_COMMAND: Guid = Guid(
    0xa08ce4d0,
    0xfa25,
    0x44ab,
    [0xb5, 0x7c, 0xc7, 0xb1, 0xc3, 0x23, 0xe0, 0xb9],
);

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemAlloc(bytes: usize) -> *mut c_void;
    fn CoTaskMemFree(ptr: *mut c_void);
}
#[link(name = "kernel32")]
extern "system" {
    fn lstrlenW(s: *const u16) -> i32;
}
mod location;

// Only the used prefixes of these two borrowed Shell interfaces are needed.
#[repr(C)]
struct ShellArray {
    table: *const ArrayTable,
}
#[repr(C)]
struct ArrayTable {
    // IUnknown, BindToHandler, GetPropertyStore, GetPropertyDescriptionList
    unused: [usize; 6],
    attributes: unsafe extern "system" fn(*mut ShellArray, u32, u32, *mut u32) -> Hr,
    count: unsafe extern "system" fn(*mut ShellArray, *mut u32) -> Hr,
    item_at: unsafe extern "system" fn(*mut ShellArray, u32, *mut *mut ShellItem) -> Hr,
}
#[repr(C)]
struct ShellItem {
    table: *const ItemTable,
}
#[repr(C)]
struct ItemTable {
    query_and_add_ref: [usize; 2],
    release: unsafe extern "system" fn(*mut ShellItem) -> u32,
    bind_and_get_parent: [usize; 2],
    display_name: unsafe extern "system" fn(*mut ShellItem, u32, *mut *mut u16) -> Hr,
}

// Both the class factory and the command have one interface at offset zero.
#[repr(C)]
struct Object {
    table: *const c_void,
    iid: Guid,
    refs: AtomicU32,
    site: Site,
}

const IID_SITE: Guid = Guid(
    0xfc4801a3,
    0x2ba9,
    0x11cf,
    [0xa2, 0x29, 0, 0xaa, 0, 0x3d, 0x73, 0x52],
);
const IID_VIEW: Guid = Guid(
    0xcde725b0,
    0xccc9,
    0x4519,
    [0x91, 0x7e, 0x32, 0x5d, 0x72, 0xfa, 0xb4, 0xce],
);
const IID_PERSIST_FOLDER2: Guid = Guid(
    0x1ac3d9f0,
    0x175c,
    0x11d1,
    [0x95, 0xbe, 0, 0x60, 0x97, 0x97, 0xea, 0x4f],
);
#[link(name = "shlwapi")]
extern "system" {
    fn IUnknown_QueryService(
        site: *mut c_void,
        service: *const Guid,
        iid: *const Guid,
        out: Out,
    ) -> Hr;
}
#[link(name = "shell32")]
extern "system" {
    fn SHGetPathFromIDListEx(pidl: *const c_void, path: *mut u16, length: u32, flags: u32) -> i32;
    fn SHGetKnownFolderPath(
        id: *const Guid,
        flags: u32,
        token: *mut c_void,
        path: *mut *mut u16,
    ) -> Hr;
}
#[repr(C)]
struct Site {
    table: *const SiteTable,
    owner: This,
    current: *mut c_void,
}
#[repr(C)]
struct SiteTable {
    query: unsafe extern "system" fn(*mut Site, *const Guid, Out) -> Hr,
    add: unsafe extern "system" fn(*mut Site) -> u32,
    release: unsafe extern "system" fn(*mut Site) -> u32,
    set_site: unsafe extern "system" fn(*mut Site, *mut c_void) -> Hr,
    get_site: unsafe extern "system" fn(*mut Site, *const Guid, Out) -> Hr,
}
static SITE_TABLE: SiteTable = SiteTable {
    query: site_query,
    add: site_add,
    release: site_release,
    set_site,
    get_site,
};
unsafe fn slot(ptr: *mut c_void, i: usize) -> *const c_void {
    *(*(ptr as *const *const *const c_void)).add(i)
}
unsafe fn ref_call(ptr: *mut c_void, i: usize) {
    if !ptr.is_null() {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(slot(ptr, i));
        f(ptr);
    }
}
unsafe extern "system" fn site_query(s: *mut Site, iid: *const Guid, out: Out) -> Hr {
    query_interface((*s).owner, iid, out)
}
unsafe extern "system" fn site_add(s: *mut Site) -> u32 {
    add_ref((*s).owner)
}
unsafe extern "system" fn site_release(s: *mut Site) -> u32 {
    release((*s).owner)
}
unsafe extern "system" fn set_site(s: *mut Site, p: *mut c_void) -> Hr {
    ref_call(p, 1);
    let old = std::ptr::replace(&mut (*s).current, p);
    ref_call(old, 2);
    S_OK
}
unsafe extern "system" fn get_site(s: *mut Site, iid: *const Guid, out: Out) -> Hr {
    if out.is_null() || iid.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    let p = (*s).current;
    if p.is_null() {
        return E_FAIL;
    }
    let query: unsafe extern "system" fn(*mut c_void, *const Guid, Out) -> Hr =
        std::mem::transmute(slot(p, 0));
    query(p, iid, out)
}
// A click on a blank area carries no selected files. Ask Explorer for the
// exact view that owns the menu, not the last active window or the process cwd.
unsafe fn background_folder(this: This) -> Result<PathBuf, Hr> {
    let site = (*this).site.current;
    if site.is_null() {
        return Err(E_FAIL);
    }
    let mut view = null_mut();
    let hr = IUnknown_QueryService(site, &IID_VIEW, &IID_VIEW, &mut view);
    if hr < 0 || view.is_null() {
        return Err(E_FAIL);
    }
    let get_folder: unsafe extern "system" fn(*mut c_void, *const Guid, Out) -> Hr =
        std::mem::transmute(slot(view, 5));
    let mut folder = null_mut();
    let hr = get_folder(view, &IID_PERSIST_FOLDER2, &mut folder);
    ref_call(view, 2);
    if hr < 0 || folder.is_null() {
        return Err(E_FAIL);
    }
    let get_cur: unsafe extern "system" fn(*mut c_void, Out) -> Hr =
        std::mem::transmute(slot(folder, 5));
    let mut pidl = null_mut();
    let hr = get_cur(folder, &mut pidl);
    ref_call(folder, 2);
    if hr < 0 || pidl.is_null() {
        return Err(E_FAIL);
    }
    let mut buf = vec![0u16; 32768];
    let desktop = std::ptr::read_unaligned(pidl.cast::<u16>()) == 0;
    let ok = SHGetPathFromIDListEx(pidl, buf.as_mut_ptr(), buf.len() as u32, 0) != 0;
    CoTaskMemFree(pidl);
    let path = if ok && buf[0] != 0 {
        let n = buf.iter().position(|&v| v == 0).unwrap_or(buf.len());
        PathBuf::from(OsString::from_wide(&buf[..n]))
    } else if desktop {
        const DESKTOP: Guid = Guid(
            0xb4bfcc3a,
            0xdb2c,
            0x424c,
            [0xb0, 0x29, 0x7f, 0xe9, 0x9a, 0x87, 0xc6, 0x41],
        );
        let mut text = null_mut();
        if SHGetKnownFolderPath(&DESKTOP, 0, null_mut(), &mut text) < 0 || text.is_null() {
            return Err(E_FAIL);
        }
        let p = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(
            text,
            lstrlenW(text) as usize,
        )));
        CoTaskMemFree(text.cast());
        p
    } else {
        return Err(E_FAIL);
    };
    if path.is_absolute() && path.is_dir() {
        Ok(path)
    } else {
        Err(E_FAIL)
    }
}

type This = *mut Object;
#[repr(C)]
struct UnknownTable {
    query_interface: unsafe extern "system" fn(This, *const Guid, Out) -> Hr,
    add_ref: unsafe extern "system" fn(This) -> u32,
    release: unsafe extern "system" fn(This) -> u32,
}
#[repr(C)]
struct FactoryTable {
    unknown: UnknownTable,
    create_instance: unsafe extern "system" fn(This, *mut c_void, *const Guid, Out) -> Hr,
    lock_server: unsafe extern "system" fn(This, i32) -> Hr,
}
type StringMethod = unsafe extern "system" fn(This, *mut ShellArray, *mut *mut u16) -> Hr;
#[repr(C)]
struct CommandTable {
    unknown: UnknownTable,
    title: StringMethod,
    icon: StringMethod,
    tooltip: StringMethod,
    canonical_name: unsafe extern "system" fn(This, *mut Guid) -> Hr,
    state: unsafe extern "system" fn(This, *mut ShellArray, i32, *mut u32) -> Hr,
    invoke: unsafe extern "system" fn(This, *mut ShellArray, *mut c_void) -> Hr,
    flags: unsafe extern "system" fn(This, *mut u32) -> Hr,
    enum_subcommands: unsafe extern "system" fn(This, Out) -> Hr,
}
const UNKNOWN: UnknownTable = UnknownTable {
    query_interface,
    add_ref,
    release,
};
static FACTORY: FactoryTable = FactoryTable {
    unknown: UNKNOWN,
    create_instance,
    lock_server,
};
static COMMAND: CommandTable = CommandTable {
    unknown: UNKNOWN,
    title,
    icon,
    tooltip,
    canonical_name,
    state,
    invoke,
    flags,
    enum_subcommands,
};
static OBJECTS: AtomicU32 = AtomicU32::new(0);
static LOCKS: AtomicU32 = AtomicU32::new(0);

unsafe fn make_object<T>(table: &'static T, iid: Guid, requested: *const Guid, out: Out) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    if requested.is_null() {
        return E_POINTER;
    }
    let want_site = iid == IID_COMMAND && *requested == IID_SITE;
    if *requested != iid && *requested != IID_UNKNOWN && !want_site {
        return E_NOINTERFACE;
    }
    let object = CoTaskMemAlloc(size_of::<Object>()).cast::<Object>();
    if object.is_null() {
        return E_OUTOFMEMORY;
    }
    write(
        object,
        Object {
            table: (table as *const T).cast(),
            iid,
            refs: AtomicU32::new(1),
            site: Site {
                table: &SITE_TABLE,
                owner: object,
                current: null_mut(),
            },
        },
    );
    OBJECTS.fetch_add(1, Ordering::SeqCst);
    *out = if want_site {
        std::ptr::addr_of_mut!((*object).site).cast()
    } else {
        object.cast()
    };
    S_OK
}

unsafe extern "system" fn query_interface(this: This, iid: *const Guid, out: Out) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    if iid.is_null() {
        return E_POINTER;
    }
    if *iid == IID_SITE && (*this).iid == IID_COMMAND {
        add_ref(this);
        *out = std::ptr::addr_of_mut!((*this).site).cast();
        return S_OK;
    }
    if *iid != IID_UNKNOWN && *iid != (*this).iid {
        return E_NOINTERFACE;
    }
    add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn add_ref(this: This) -> u32 {
    (*this).refs.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}
unsafe extern "system" fn release(this: This) -> u32 {
    let count = (*this).refs.fetch_sub(1, Ordering::AcqRel).wrapping_sub(1);
    if count == 0 {
        ref_call((*this).site.current, 2);
        CoTaskMemFree(this.cast());
        OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
    count
}
unsafe extern "system" fn create_instance(
    _: This,
    outer: *mut c_void,
    iid: *const Guid,
    out: Out,
) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    if !outer.is_null() {
        return CLASS_E_NOAGGREGATION;
    }
    make_object(&COMMAND, IID_COMMAND, iid, out)
}
unsafe extern "system" fn lock_server(_: This, lock: i32) -> Hr {
    if lock != 0 {
        LOCKS.fetch_add(1, Ordering::SeqCst);
    } else if LOCKS
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
        .is_err()
    {
        return E_FAIL;
    }
    S_OK
}

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const Guid,
    iid: *const Guid,
    out: Out,
) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    if class.is_null() {
        return E_POINTER;
    }
    if *class != CLSID {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    make_object(&FACTORY, IID_FACTORY, iid, out)
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> Hr {
    if OBJECTS.load(Ordering::SeqCst) == 0 && LOCKS.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

unsafe fn shell_string(out: *mut *mut u16, value: &str) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    let buf = CoTaskMemAlloc((value.encode_utf16().count() + 1) * size_of::<u16>()).cast::<u16>();
    if buf.is_null() {
        return E_OUTOFMEMORY;
    }
    for (i, unit) in value.encode_utf16().chain(std::iter::once(0)).enumerate() {
        buf.add(i).write(unit);
    }
    *out = buf;
    S_OK
}
unsafe extern "system" fn title(_: This, _: *mut ShellArray, out: *mut *mut u16) -> Hr {
    // Explorer follows the Windows display language before either app profile loads.
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    shell_string(out, match GetUserDefaultUILanguage() & 0x03ff {
        0x04 => "使用 AlderFlow 開啟",
        0x11 => "AlderFlow で開く",
        _ => "Open with AlderFlow",
    })
}
unsafe extern "system" fn icon(_: This, _: *mut ShellArray, out: *mut *mut u16) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    let Some(path) = location::launcher() else { return E_NOTIMPL };
    shell_string(out, &format!("\"{}\",0", path.display()))
}
unsafe extern "system" fn tooltip(_: This, _: *mut ShellArray, out: *mut *mut u16) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    E_NOTIMPL
}
unsafe extern "system" fn canonical_name(_: This, out: *mut Guid) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = CLSID;
    S_OK
}
unsafe extern "system" fn flags(_: This, out: *mut u32) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0; // ECF_DEFAULT
    S_OK
}
unsafe extern "system" fn enum_subcommands(_: This, out: Out) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    E_NOTIMPL
}

unsafe fn item_count(items: *mut ShellArray) -> Option<u32> {
    if items.is_null() {
        return Some(0);
    }
    let mut n = 0;
    (((*(*items).table).count)(items, &mut n) >= 0).then_some(n)
}

unsafe extern "system" fn state(_: This, items: *mut ShellArray, _: i32, out: *mut u32) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    // Explorer can initially supply a null, incomplete or marshalled array.
    // Resolving SFGAO_FILESYSTEM here incorrectly hides real files. The shell
    // already filters by the registered item types. Resolve paths on Invoke.
    *out = if location::launcher().is_some() && !matches!(item_count(items), Some(n) if n > 1) {
        0
    } else {
        2
    };
    S_OK
}

unsafe fn selected_path(items: *mut ShellArray) -> Result<PathBuf, Hr> {
    const SIGDN_FILESYSPATH: u32 = 0x80058000;
    let mut item = null_mut();
    let hr = ((*(*items).table).item_at)(items, 0, &mut item);
    if hr < 0 {
        return Err(hr);
    }
    if item.is_null() {
        return Err(E_FAIL);
    }
    let mut raw = null_mut();
    let hr = ((*(*item).table).display_name)(item, SIGDN_FILESYSPATH, &mut raw);
    ((*(*item).table).release)(item);
    if hr < 0 {
        return Err(hr);
    }
    if raw.is_null() {
        return Err(E_FAIL);
    }
    let units = std::slice::from_raw_parts(raw, lstrlenW(raw) as usize);
    let path = PathBuf::from(OsString::from_wide(units));
    CoTaskMemFree(raw.cast());
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(E_INVALIDARG)
    }
}

unsafe extern "system" fn invoke(this: This, items: *mut ShellArray, _: *mut c_void) -> Hr {
    let Some(launcher) = location::launcher() else { return E_INVALIDARG };
    let result = match item_count(items) {
        Some(0) => background_folder(this),
        Some(1) | None if !items.is_null() => selected_path(items),
        _ => Err(E_INVALIDARG),
    };
    let path = match result {
        Ok(path) => path,
        Err(hr) => return hr,
    };
    // Check the actual directory bit only after the user clicks. Shell folders
    // include ZIP archives, and a folder link must be handed off as the .lnk.
    let action = if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
    {
        "--shortcut"
    } else if path.is_dir() {
        "--open"
    } else {
        "--select"
    };
    match Command::new(launcher)
        .arg(action)
        .arg(path)
        .spawn()
    {
        Ok(_) => S_OK,
        Err(error) => match error.raw_os_error() {
            Some(code) if code > 0 => (0x80070000u32 | (code as u32 & 0xffff)) as Hr,
            _ => E_FAIL,
        },
    }
}
