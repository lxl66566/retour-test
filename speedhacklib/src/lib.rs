// speedhacklib.dll

pub mod utils;

use std::{
    error::Error,
    ffi::{CStr, CString},
    iter, mem,
    os::{raw::c_void, windows::prelude::OsStrExt},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use retour::static_detour;
use windows::{
    core::{BOOL, PCSTR, PCWSTR},
    Win32::{
        Foundation::{HANDLE, HMODULE},
        System::{
            LibraryLoader::{GetModuleFileNameW, GetModuleHandleW, GetProcAddress, LoadLibraryA},
            SystemServices::{DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH},
        },
    },
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// 要特殊处理的DLL列表
const HOOKED_DLLS: &[&str] = &["MMDevAPI.dll", "dsound.dll"];

// 全局静态变量，用于存储本DLL (speedhacklib.dll) 所在的目录
static DLL_DIR: OnceLock<PathBuf> = OnceLock::new();

// ... (detour_fn_type! 和 inject! 宏保持不变) ...
macro_rules! detour_fn_type {
    ($(($hooktype: ident => $($content: tt)*))*) => {
        static_detour! {
            $(static $hooktype: $($content)*;)*
        }
        $(type $hooktype = $($content)*;)*
    };
}

detour_fn_type!(
    (LoadLibraryAHook => unsafe extern "system" fn(PCSTR) -> HMODULE)
    (LoadLibraryWHook => unsafe extern "system" fn(PCWSTR) -> HMODULE)
);

macro_rules! inject {
    ($module: expr, $symbol: expr, $hooktype: ident, $function: ident) => {
        if let Some(address) = get_module_symbol_address($module, $symbol) {
            unsafe {
                let target: $hooktype = mem::transmute(address);
                // 初始化并启用 detour
                $hooktype.initialize(target, $function)?.enable()?;
            }
        }
    };
}

fn inject_all() -> Result<()> {
    inject!(
        "kernel32.dll",
        "LoadLibraryA",
        LoadLibraryAHook,
        loadlibrarya_detour
    );
    inject!(
        "kernel32.dll",
        "LoadLibraryW",
        LoadLibraryWHook,
        loadlibraryw_detour
    );
    Ok(())
}

/// `LoadLibraryA`的detour函数
fn loadlibrarya_detour(lp_lib_file_name: PCSTR) -> HMODULE {
    unsafe {
        let path_str_lossy =
            CStr::from_ptr(lp_lib_file_name.as_ptr() as *const i8).to_string_lossy();
        let file_name = Path::new(path_str_lossy.as_ref())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");

        if HOOKED_DLLS
            .iter()
            .any(|&dll| dll.eq_ignore_ascii_case(file_name))
        {
            // 从全局变量获取我们DLL所在的目录
            if let Some(dll_dir) = DLL_DIR.get() {
                let full_path = dll_dir.join(file_name);
                println!(
                    "[LoadLibraryA] Hooked DLL detected: {}. Attempting to load from {:?}.",
                    file_name, full_path
                );

                if let Some(full_path_str) = full_path.to_str() {
                    if let Ok(c_full_path) = CString::new(full_path_str) {
                        let pcstr_full_path = PCSTR::from_raw(c_full_path.as_ptr() as *const u8);

                        // 注意：这里直接调用原始的 LoadLibraryA API，而不是 detour 后的版本
                        match LoadLibraryA(pcstr_full_path) {
                            Ok(hmodule) => {
                                println!(
                                    "[LoadLibraryA] Successfully loaded from absolute path: {}",
                                    full_path_str
                                );
                                return hmodule;
                            }
                            Err(e) => {
                                println!("[LoadLibraryA] Failed to load from absolute path '{}': {:?}. Falling back.", full_path_str, e);
                            }
                        }
                    }
                }
            }
        }

        LoadLibraryAHook.call(lp_lib_file_name)
    }
}

/// `LoadLibraryW`的detour函数
fn loadlibraryw_detour(lp_lib_file_name: PCWSTR) -> HMODULE {
    unsafe {
        let path_len = wcslen(lp_lib_file_name.as_ptr());
        let path_slice = std::slice::from_raw_parts(lp_lib_file_name.as_ptr(), path_len);
        let path_string = String::from_utf16_lossy(path_slice);
        let file_name = Path::new(&path_string)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");

        if HOOKED_DLLS
            .iter()
            .any(|&dll| dll.eq_ignore_ascii_case(file_name))
        {
            if let Some(dll_dir) = DLL_DIR.get() {
                let full_path = dll_dir.join(file_name);
                println!(
                    "[LoadLibraryW] Hooked DLL detected: {}. Attempting to load from {:?}.",
                    file_name, full_path
                );

                let wide_full_path: Vec<u16> = full_path
                    .as_os_str()
                    .encode_wide()
                    .chain(iter::once(0))
                    .collect();
                let pcwstr_full_path = PCWSTR::from_raw(wide_full_path.as_ptr());

                // ==========================================================
                // 关键修正：必须调用原始函数，而不是再次调用 LoadLibraryW
                // 使用 detour 库提供的 .call() 方法来调用原始函数
                // ==========================================================
                let hmodule = LoadLibraryWHook.call(pcwstr_full_path);

                if !hmodule.is_invalid() {
                    println!(
                        "[LoadLibraryW] Successfully loaded from absolute path: {:?}",
                        full_path
                    );
                } else {
                    println!(
                        "[LoadLibraryW] Failed to load from absolute path '{:?}'. Falling back.",
                        full_path
                    );
                }
                // 无论成功与否都返回结果，或者在失败时决定是否回退到原始调用
                return hmodule;
            }
        }

        // 如果不是我们要 Hook 的 DLL，或者查找路径失败，则调用原始函数处理
        LoadLibraryWHook.call(lp_lib_file_name)
    }
}

// ... (get_module_symbol_address 和 wcslen 保持不变) ...
/// 获取模块中函数的地址
fn get_module_symbol_address(module: &str, symbol: &str) -> Option<usize> {
    let module = module
        .encode_utf16()
        .chain(iter::once(0))
        .collect::<Vec<u16>>();
    let symbol = CString::new(symbol).unwrap();
    unsafe {
        let handle = GetModuleHandleW(PCWSTR(module.as_ptr() as _)).unwrap();
        GetProcAddress(handle, PCSTR(symbol.as_ptr() as _)).map(|func| func as usize)
    }
}

/// 輔助函數，用於計算寬字符串長度
unsafe fn wcslen(ptr: *const u16) -> usize {
    let mut len = 0;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    len
}

#[no_mangle]
unsafe extern "system" fn DllMain(hinst: HANDLE, reason: u32, _reserved: *mut c_void) -> BOOL {
    match reason {
        DLL_PROCESS_ATTACH => {
            // 在附加时，获取本DLL的路径并存储
            let mut buffer = vec![0u16; 1024];
            let len = GetModuleFileNameW(Some(HMODULE(hinst.0 as *mut _)), &mut buffer);
            if len > 0 {
                buffer.truncate(len as usize);
                let dll_path = PathBuf::from(String::from_utf16_lossy(&buffer));
                if let Some(parent_dir) = dll_path.parent() {
                    // 初始化全局变量
                    let _ = DLL_DIR.set(parent_dir.to_path_buf());
                }
            }

            // 直接在这里注入，而不是创建新线程
            println!("[DllMain] Attaching and injecting hooks...");
            if let Err(e) = inject_all() {
                println!("[DllMain] Injection error: {:?}", e);
            }
        }
        DLL_PROCESS_DETACH => {
            println!("[DllMain] Detaching.");
        }
        _ => {}
    };
    BOOL::from(true)
}
