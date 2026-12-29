//! A single per-user activation task. Its enabled flag is the saved preference.
//! No login watcher, password, service or elevation.
use std::{
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows::{
    core::{Interface, BSTR, VARIANT},
    Win32::{
        Foundation::VARIANT_BOOL,
        System::{Com::*, TaskScheduler::*},
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree},
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY,
        TOKEN_USER,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

const DESCRIPTION: &str = "Codex Performance Usage v2 - follow Codex activation";
const SUBSCRIPTION:&str="<QueryList><Query Id='0' Path='Microsoft-Windows-AppModel-Runtime/Admin'><Select Path='Microsoft-Windows-AppModel-Runtime/Admin'>*[System[EventID=201] and EventData[Data[@Name='ApplicationName']='OpenAI.Codex_2p2nqsd0c76g0!App' and (Data[@Name='ImageName']='ChatGPT.exe' or Data[@Name='ImageName']='Codex.exe')]]</Select></Query></QueryList>";
const COLLISION: &str =
    "同名任务的设置不匹配或原程序仍在，已保留原设置。请在原目录管理随启，或在任务计划程序中核对。";
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    FirstRun,
    Status,
    Set(bool),
    Remove,
}

fn sid() -> Result<String, String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err("无法读取当前用户身份。".into());
        }
        let mut buf = [0usize; 64];
        let mut needed = 0;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            std::mem::size_of_val(&buf) as u32,
            &mut needed,
        );
        CloseHandle(token);
        if ok == 0 {
            return Err("无法读取当前用户标识。".into());
        }
        let mut ptr = null_mut();
        if ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut ptr) == 0 {
            return Err("无法解析当前用户标识。".into());
        }
        let id = windows::core::PCWSTR(ptr).to_string();
        LocalFree(ptr.cast());
        id.map_err(|_| "无法解析当前用户标识。".into())
    }
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn definition(user: &str, path: &Path, enabled: bool) -> Result<String, String> {
    let exe = path.to_str().ok_or("程序路径无法读取。")?;
    let dir = path
        .parent()
        .and_then(Path::to_str)
        .ok_or("程序目录无法读取。")?;
    if !path.is_absolute() || exe.starts_with(r"\\") || exe.contains('%') {
        return Err("请将程序解压到本地固定目录，路径中请勿包含百分号。".into());
    }
    let query = escape(SUBSCRIPTION);
    let cmd = escape(exe);
    let dir = escape(dir);
    Ok(format!(
        r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Description>{DESCRIPTION}</Description></RegistrationInfo>
<Triggers><EventTrigger><Enabled>true</Enabled><Subscription>{query}</Subscription></EventTrigger></Triggers>
<Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><Enabled>{enabled}</Enabled><ExecutionTimeLimit>PT0S</ExecutionTimeLimit></Settings>
<Actions Context="Author"><Exec><Command>{cmd}</Command><Arguments>--follow</Arguments><WorkingDirectory>{dir}</WorkingDirectory></Exec></Actions></Task>"#
    ))
}

fn win(err: windows::core::Error) -> String {
    format!(
        "Windows 任务计划程序返回错误 0x{:08X}。请检查任务计划程序是否可用。",
        err.code().0
    )
}

// Only repair a missing target. An inaccessible path, or another working
// installation, is not evidence that the user moved the program.
fn needs_repair(old: &Path, exe: &Path, action: Action) -> Result<bool, String> {
    if old
        .to_string_lossy()
        .eq_ignore_ascii_case(&exe.to_string_lossy())
    {
        return Ok(false);
    }
    if matches!(action, Action::Status | Action::Set(false))
        || !old.is_absolute()
        || old.to_string_lossy().starts_with(r"\\")
        || !old.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
            [
                "CodexPerformanceUsage.exe",
                "CodexPerformanceUsageAlpha.exe",
            ]
            .iter()
            .any(|v| n.eq_ignore_ascii_case(v))
        })
        || !matches!(old.try_exists(), Ok(false))
    {
        return Err(COLLISION.into());
    }
    Ok(true)
}

unsafe fn target(task: &IRegisteredTask, user: &str) -> Result<PathBuf, String> {
    let def = task.Definition().map_err(win)?;
    let mut desc = BSTR::new();
    def.RegistrationInfo()
        .map_err(win)?
        .Description(&mut desc)
        .map_err(win)?;
    let actions = def.Actions().map_err(win)?;
    let triggers = def.Triggers().map_err(win)?;
    let (mut a, mut t) = (0, 0);
    actions.Count(&mut a).map_err(win)?;
    triggers.Count(&mut t).map_err(win)?;
    let principal = def.Principal().map_err(win)?;
    let mut level = TASK_RUNLEVEL_LUA;
    let mut login = TASK_LOGON_INTERACTIVE_TOKEN;
    principal.RunLevel(&mut level).map_err(win)?;
    principal.LogonType(&mut login).map_err(win)?;
    if desc != DESCRIPTION
        || a != 1
        || t != 1
        || level != TASK_RUNLEVEL_LUA
        || login != TASK_LOGON_INTERACTIVE_TOKEN
        || !task
            .Xml()
            .map_err(win)?
            .to_string()
            .contains(&format!("<UserId>{user}</UserId>"))
    {
        return Err(COLLISION.into());
    }
    let action: IExecAction = actions.get_Item(1).map_err(win)?.cast().map_err(win)?;
    let trigger: IEventTrigger = triggers.get_Item(1).map_err(win)?.cast().map_err(win)?;
    let (mut cmd, mut args, mut sub) = (BSTR::new(), BSTR::new(), BSTR::new());
    action.Path(&mut cmd).map_err(win)?;
    action.Arguments(&mut args).map_err(win)?;
    trigger.Subscription(&mut sub).map_err(win)?;
    let mut dir = BSTR::new();
    action.WorkingDirectory(&mut dir).map_err(win)?;
    let old = PathBuf::from(cmd.to_string());
    if old.parent() != Some(Path::new(&dir.to_string()))
        || args != "--follow"
        || sub != SUBSCRIPTION
    {
        return Err(COLLISION.into());
    }
    let mut enabled = VARIANT_BOOL(0);
    trigger.Enabled(&mut enabled).map_err(win)?;
    if enabled.0 == 0 {
        return Err("计划任务的启动触发器已禁用，请检查 Windows 任务计划程序。".into());
    }
    Ok(old)
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

// Opening an EXE in an archive normally launches a copy under a temporary
// directory. Never persist that copy in Task Scheduler.
fn under_dir(exe: &Path, root: &Path) -> bool {
    root.is_absolute()
        && root.parent().is_some()
        && exe.ancestors().skip(1).any(|p| {
            p.to_string_lossy()
                .eq_ignore_ascii_case(&root.to_string_lossy())
        })
}
pub fn temporary() -> bool {
    static TEMP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TEMP.get_or_init(|| {
        let Ok(exe) = std::env::current_exe() else {
            return true;
        };
        let local = std::env::var_os("LOCALAPPDATA").map(|root| PathBuf::from(root).join("Temp"));
        [
            Some(std::env::temp_dir()),
            std::env::var_os("TEMP").map(PathBuf::from),
            local,
        ]
        .into_iter()
        .flatten()
        .any(|root| under_dir(&exe, &root))
    })
}

pub fn configure(action: Action) -> Result<bool, String> {
    if temporary() {
        return Err("请先将主程序从临时目录拖到固定文件夹，再设置随启。".into());
    }
    let user = sid()?;
    let exe = std::env::current_exe().map_err(|_| "无法确定程序位置。")?;
    let name = BSTR::from(format!("Codex Performance Usage - {user}").as_str());
    configure_task(action, user, exe, name)
}

fn configure_task(action: Action, user: String, exe: PathBuf, name: BSTR) -> Result<bool, String> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(win)?;
        let _guard = Apartment;
        let svc: ITaskService =
            CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).map_err(win)?;
        let empty = VARIANT::default();
        svc.Connect(&empty, &empty, &empty, &empty).map_err(win)?;
        let root = svc.GetFolder(&BSTR::from("\\")).map_err(win)?;
        let register = |mode: TASK_CREATION, enabled: bool| {
            let xml = definition(&user, &exe, enabled)?;
            root.RegisterTask(
                &name,
                &BSTR::from(xml.as_str()),
                mode.0,
                &VARIANT::from(user.as_str()),
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &empty,
            )
            .map_err(win)
        };
        let mut task = match root.GetTask(&name) {
            Ok(task) => task,
            Err(e) if e.code().0 as u32 == 0x80070002 => {
                if !matches!(action, Action::FirstRun | Action::Set(true)) {
                    return Ok(false);
                }
                register(TASK_CREATE, true)?
            }
            Err(e) => return Err(win(e)),
        };
        let old = target(&task, &user)?;
        let moved = needs_repair(&old, &exe, action)?;
        if action == Action::Remove {
            root.DeleteTask(&name, 0).map_err(win)?;
            return Ok(false);
        }
        if moved {
            let was_on = task.Enabled().map_err(win)?.0 != 0;
            task = register(TASK_UPDATE, was_on)?;
            if target(&task, &user)? != exe || (task.Enabled().map_err(win)?.0 != 0) != was_on {
                return Err("随启路径更新后未通过核对，请检查任务计划程序。".into());
            }
        }
        if let Action::Set(on) = action {
            task.SetEnabled(VARIANT_BOOL(if on { -1 } else { 0 }))
                .map_err(win)?;
        }
        let enabled = task.Enabled().map_err(win)?.0 != 0;
        if let Action::Set(want) = action {
            if enabled != want {
                return Err("Windows 未保存随启选择，请检查计划任务。".into());
            }
        }
        Ok(enabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temporary_paths_use_directory_boundaries() {
        let root = Path::new(r"E:\Temp");
        assert!(under_dir(Path::new(r"e:\TEMP\7zO123\app.exe"), root));
        assert!(under_dir(Path::new(r"E:\Temp\Temp1_App.zip\app.exe"), root));
        assert!(!under_dir(Path::new(r"E:\TemporaryApps\app.exe"), root));
        assert!(!under_dir(
            Path::new(r"E:\Tools\app.exe"),
            Path::new(r"E:\")
        ));
    }
    #[test]
    #[ignore = "creates and removes an isolated Windows test task"]
    fn scheduler_roundtrip() {
        let user = sid().unwrap();
        let label = format!(
            "Codex Performance Usage QA {}-{}",
            std::process::id(),
            crate::quota::now()
        );
        let a = std::env::temp_dir()
            .join(&label)
            .join("CodexPerformanceUsageAlpha.exe");
        let b = a.with_file_name("CodexPerformanceUsage.exe");
        let run = |action, path: &Path| {
            configure_task(
                action,
                user.clone(),
                path.to_owned(),
                BSTR::from(label.as_str()),
            )
        };
        assert_eq!(run(Action::Status, &a), Ok(false));
        let check = std::panic::catch_unwind(|| {
            assert_eq!(run(Action::FirstRun, &a), Ok(true));
            assert_eq!(run(Action::Set(false), &a), Ok(false));
            assert_eq!(run(Action::FirstRun, &b), Ok(false));
            assert_eq!(run(Action::Status, &b), Ok(false));
            assert_eq!(run(Action::Set(true), &b), Ok(true));
            assert_eq!(run(Action::FirstRun, &a), Ok(true));
        });
        assert_eq!(run(Action::Remove, &a), Ok(false));
        assert_eq!(run(Action::Remove, &a), Ok(false));
        check.unwrap();
    }
    #[test]
    fn user_scoped_event_no_delay_or_shell() {
        let xml = definition("S-1-5-21-100", Path::new(r"E:\测试 & bar\app.exe"), true).unwrap();
        assert!(xml.contains(r"<Command>E:\测试 &amp; bar\app.exe</Command>"));
        assert!(
            xml.contains("InteractiveToken")
                && xml.contains("LeastPrivilege")
                && xml.contains("EventID=201")
        );
        assert!(xml.contains("<Arguments>--follow</Arguments>"));
        assert!(!xml.contains("<Delay>") && !xml.contains("<LogonTrigger>"));
        assert!(definition("u", Path::new(r"\\share\bad\test.exe"), true).is_err());
    }
    #[test]
    fn moved_install_preserves_choice_and_refuses_collisions() {
        let exe = std::env::current_exe().unwrap();
        let path = std::env::temp_dir()
            .join(format!("rc-follow-{}", std::process::id()))
            .join("CodexPerformanceUsage.exe");
        assert_eq!(needs_repair(&path, &exe, Action::FirstRun), Ok(true));
        assert!(needs_repair(&path, &exe, Action::Status).is_err());
        assert!(needs_repair(&path.with_file_name("other.exe"), &exe, Action::Remove).is_err());
        assert_eq!(needs_repair(&exe, &exe, Action::Status), Ok(false));
        assert!(definition("u", &exe, false)
            .unwrap()
            .contains("<Enabled>false</Enabled>"));
    }
}
