use std::{error::Error, ffi::OsStr, mem, os::windows::ffi::OsStrExt, path::Path};

use dll_syringe::{process::OwnedProcess, Syringe};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, GetLastError, HANDLE},
        System::Threading::{
            CreateProcessW, ResumeThread, CREATE_SUSPENDED, PROCESS_INFORMATION, STARTUPINFOW,
        },
    },
};

// =================================================================
// 配置保持不变
// =================================================================
const TARGET_EXE: &str = r"manosaba.exe";

fn find_dll_path() -> &'static Path {
    let p = Path::new("speedhacklib.dll");
    assert!(p.exists(), "请先编译你的 hook DLL (speedhacklib.dll)");
    p
}
// =================================================================

/// 一个 RAII 守护结构，用于自动关闭 PROCESS_INFORMATION 中的句柄。
/// 当这个结构的实例离开作用域时，它的 `drop` 方法会被调用，
/// 从而确保 hProcess 和 hThread 句柄被安全地关闭。
struct ProcessInfoGuard {
    pi: PROCESS_INFORMATION,
}

impl ProcessInfoGuard {
    fn new(pi: PROCESS_INFORMATION) -> Self {
        Self { pi }
    }

    // 提供对内部字段的安全访问
    fn process_id(&self) -> u32 {
        self.pi.dwProcessId
    }

    fn thread_handle(&self) -> HANDLE {
        self.pi.hThread
    }
}

impl Drop for ProcessInfoGuard {
    fn drop(&mut self) {
        // unsafe 因为我们在和裸句柄交互
        unsafe {
            if !self.pi.hProcess.is_invalid() {
                CloseHandle(self.pi.hProcess).unwrap();
            }
            if !self.pi.hThread.is_invalid() {
                CloseHandle(self.pi.hThread).unwrap();
            }
        }
    }
}
/// 使用“创建挂起进程”的方式启动一个EXE并注入DLL
fn create_process_with_dll(exe_path: &Path, dll_path: &Path) -> Result<u32, Box<dyn Error>> {
    let exe_path_wide: Vec<u16> = OsStr::new(exe_path)
        .encode_wide()
        .chain(std::iter::once(0)) // 添加 null 终止符
        .collect();
    // CreateProcessW 可能会修改命令行字符串，所以我们克隆一份可变的
    let mut command_line_wide = exe_path_wide.clone();

    let startup_info = STARTUPINFOW {
        cb: mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut process_info = PROCESS_INFORMATION::default();

    println!("准备启动目标进程: {:?}", exe_path);
    println!("启动模式: 挂起 (CREATE_SUSPENDED)");

    // 1. 以挂起模式创建进程
    // =================================
    // **已修正**：遵循 windows-rs 的函数签名进行调用
    unsafe {
        CreateProcessW(
            PCWSTR::from_raw(exe_path_wide.as_ptr()), // lpApplicationName
            Some(PWSTR(command_line_wide.as_mut_ptr())), // lpCommandLine (可写)
            None,                                     // lpProcessAttributes
            None,                                     // lpThreadAttributes
            false,                                    // bInheritHandles
            CREATE_SUSPENDED,                         // dwCreationFlags
            None,                                     // lpEnvironment
            None,                                     // lpCurrentDirectory
            &startup_info,                            // lpStartupInfo
            &mut process_info,                        // lpProcessInformation
        )
    }?; // 直接使用 '?' 操作符处理 Result，如果失败则返回错误

    // 将 process_info 包装在 RAII 守护中，确保句柄总是被关闭
    let process_guard = ProcessInfoGuard::new(process_info);

    println!("进程已成功创建并挂起. PID: {}", process_guard.process_id());

    // 2. 注入 DLL
    // =================================
    println!("正在向目标进程注入DLL: {:?}", dll_path);
    let target_process = OwnedProcess::from_pid(process_guard.process_id())?;
    let syringe = Syringe::for_process(target_process);
    syringe.inject(dll_path)?;
    println!("DLL 注入成功!");

    // 3. 恢复进程主线程的运行
    // =================================
    println!("恢复进程主线程...");
    let resume_result = unsafe { ResumeThread(process_guard.thread_handle()) };
    if resume_result == u32::MAX {
        // ResumeThread 是一个较旧的API，仍然需要通过 GetLastError 获取错误信息
        let error = unsafe { GetLastError() };
        return Err(format!("ResumeThread 失败，错误: {}", error.0).into());
    }
    println!("进程已恢复运行.");

    // 函数成功结束，返回 PID。process_guard 将在此处离开作用域并自动关闭句柄。
    Ok(process_guard.process_id())
}

fn main() {
    let dll_to_inject = find_dll_path();
    let target_exe = Path::new(TARGET_EXE);

    match create_process_with_dll(target_exe, dll_to_inject) {
        Ok(pid) => {
            println!(
                "\n操作成功! 进程 {} 已启动并被注入了 {}.",
                pid,
                dll_to_inject.display()
            );
        }
        Err(e) => {
            eprintln!("\n操作失败: {}", e);
        }
    }
}
