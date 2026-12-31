//! THE INSTALLER. There is no separate setup program: keylight.exe installs itself.
//!
//!   keylight.exe               asks if it should install itself, unless it has
//!   keylight.exe --install     installs without asking
//!   keylight.exe --uninstall   removes it; Windows' "Installed apps" uses this
//!
//! Installing means:
//!   1. copy the program to your own folder for programs,
//!      C:\Users\<you>\AppData\Local\Programs\KeyLight
//!   2. add it to your Start menu and your desktop
//!   3. list it in Settings > Apps > Installed apps
//!   4. start it with Windows, if you want that
//!
//! All of this belongs to your own account, so it needs no administrator rights.
//! (C:\Program Files is for all users of the PC, and does need them.)

use crate::admin_typing::we_are_admin;
use crate::dialog::{self, Mood, Question};
use crate::settings::Settings;
use crate::{startup, ui};
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;
use windows::core::{w, Error, Interface, Result, GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, E_FAIL, LPARAM, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ,
    RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_UserProgramFiles, FOLDERID_Windows, IShellLinkW,
    SHGetKnownFolderPath, ShellLink, KF_FLAG_DONT_VERIFY,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// The words that main.rs understands on the command line.
pub const INSTALL: &str = "--install";
pub const UNINSTALL: &str = "--uninstall";

/// What the old program is called while it waits to be deleted.
const REMOVED: &str = "keylight-removed-";

/// Where Windows keeps its list of installed apps, in the registry.
const APP_LIST: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\KeyLight");

/// What you chose in the install window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Choices {
    pub start_with_windows: bool,
    pub desktop_icon: bool,
}

pub enum Answer {
    Install(Choices),
    JustRun,
    Cancel,
}

/// Where the installed program belongs.
pub fn installed_program() -> Result<PathBuf> {
    Ok(folder(&FOLDERID_UserProgramFiles)?
        .join("KeyLight")
        .join("keylight.exe"))
}

/// Are we the installed copy, or one from somewhere else, such as Downloads?
pub fn is_installed() -> bool {
    match (std::env::current_exe(), installed_program()) {
        (Ok(us), Ok(installed)) => same_path(&us, &installed),
        _ => false,
    }
}

/// Windows sees "Keylight.EXE" and "keylight.exe" as the same file.
fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// How the switches in the install window start out.
pub fn usual_choices() -> Choices {
    // On an update, the desktop icon stays the way it is now.
    let has_icon = || folder(&FOLDERID_Desktop).is_ok_and(|f| shortcut_in(f).exists());
    Choices {
        start_with_windows: Settings::load().start_with_windows,
        desktop_icon: !is_in_app_list() || has_icon(),
    }
}

pub fn ask() -> Answer {
    let update = installed_program().is_ok_and(|program| program.exists());
    let usual = usual_choices();
    let reply = dialog::ask(
        None,
        &Question {
            mood: Mood::Fine,
            title: if update {
                "Update KeyLight"
            } else {
                "Install KeyLight"
            },
            text: if update {
                "Replaces the installed version with this one. Your settings stay as they are."
            } else {
                "Your keyboard lights up while you type, and goes dark when you stop."
            },
            switches: &[
                ("Start with Windows", usual.start_with_windows),
                ("Desktop icon", usual.desktop_icon),
            ],
            buttons: &[if update { "Update" } else { "Install" }, "Just run it"],
        },
    );
    match (reply.button, reply.switches.as_slice()) {
        (Some(0), &[start_with_windows, desktop_icon]) => Answer::Install(Choices {
            start_with_windows,
            desktop_icon,
        }),
        (Some(1), _) => Answer::JustRun,
        _ => Answer::Cancel,
    }
}

pub fn install(choices: Choices) {
    if let Err(error) = try_install(choices) {
        show("KeyLight couldn't be installed", &error);
    }
}

fn try_install(choices: Choices) -> Result<()> {
    let program = installed_program()?;
    let was_running = stop_the_running_one()?;

    if !is_installed() {
        if let Err(error) = copy_to(&program) {
            // Nothing has changed, so start the old version again.
            if was_running && program.exists() {
                let _ = start_normally(&program, &[startup::BACKGROUND]);
            }
            return Err(error);
        }
    }

    // The program is in place, so KeyLight works. If one of the extras fails, say
    // so, but carry on.
    let extras = [
        add_to_start_menu(&program),
        set_desktop_icon(&program, choices.desktop_icon),
        set_start_with_windows(&program, choices.start_with_windows),
        add_to_app_list(&program),
    ];
    // `filter_map` with `err` keeps only the errors.
    for error in extras.into_iter().filter_map(Result::err) {
        show("One part didn't work", &error);
    }

    start_normally(&program, &[])
}

/// Moves this program out of the folder it was started from.
///
/// Every running program has a CURRENT FOLDER, where it looks for files without a full
/// path. Windows won't delete or rename a folder while it is someone's current folder,
/// and a program passes its own on to the programs it starts. So without this, KeyLight
/// would keep the folder or USB stick you installed it from "in use". The Windows
/// folder never goes away, so nobody minds us being there.
pub fn leave_the_folder() {
    if let Ok(windows) = folder(&FOLDERID_Windows) {
        let _ = std::env::set_current_dir(windows);
    }
}

/// Starts the installed program with normal rights. `words` are for its command line,
/// like `--background`.
fn start_normally(program: &Path, words: &[&str]) -> Result<()> {
    if we_are_admin() {
        // You used "Run as administrator" for the installer. A program we start
        // would get those rights too. Explorer (your desktop) has normal rights,
        // so ask it to start KeyLight for us. It can't pass on our words, so then the
        // settings window opens as well. That is better than having too many rights.
        let explorer = folder(&FOLDERID_Windows)?.join("explorer.exe");
        Command::new(explorer).arg(program).spawn()?;
    } else {
        Command::new(program).args(words).spawn()?;
    }
    Ok(())
}

fn add_to_start_menu(program: &Path) -> Result<()> {
    make_shortcut(program, folder(&FOLDERID_Programs)?)
}

fn set_desktop_icon(program: &Path, wanted: bool) -> Result<()> {
    let desktop = folder(&FOLDERID_Desktop)?;
    if wanted {
        make_shortcut(program, desktop)
    } else {
        Ok(remove_if_there(&shortcut_in(desktop))?)
    }
}

fn set_start_with_windows(program: &Path, on: bool) -> Result<()> {
    startup::set(program, on)?;
    // Remember it, so that the switch in the settings window is right as well.
    let mut settings = Settings::load();
    settings.start_with_windows = on;
    Ok(settings.save()?)
}

/// Puts a copy of ourselves where the installed program belongs.
fn copy_to(program: &Path) -> Result<()> {
    clear_leftovers(program);
    if let Some(folder) = program.parent() {
        fs::create_dir_all(folder)?;
    }
    // Copy under another name first, so a copy that fails halfway through can't
    // damage a version that works.
    let draft = program.with_extension("new");
    copy_contents(&std::env::current_exe()?, &draft)?;
    if patiently(|| fs::rename(&draft, program)).is_err() {
        // The old version is still in use, so move it out of the way.
        let old = move_away(program)?;
        if let Err(error) = patiently(|| fs::rename(&draft, program)) {
            // Put the old version back, so there still is one that works.
            let _ = fs::rename(old, program);
            return Err(error.into());
        }
    }
    Ok(())
}

/// Copies what is in a file, and nothing else.
///
/// Windows sticks an invisible note on a file from the internet, the "mark of the web",
/// and may ask "are you sure?" when you open it. You have already answered that for the
/// installer. `fs::copy` would copy the note as well, and then Windows might ask again
/// each time KeyLight starts by itself.
fn copy_contents(from: &Path, to: &Path) -> std::io::Result<()> {
    // Writing into an old file could leave an old note on it, so start with a new one.
    remove_if_there(to)?;
    fs::write(to, fs::read(from)?)
}

/// Tries something for up to a second. A virus scanner often opens a new program
/// for a moment to check it, and then nobody else can move it.
fn patiently(job: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 0..10 {
        if job().is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    job()
}

/// Asks if you really want to remove KeyLight.
pub fn ask_to_remove() -> bool {
    let reply = dialog::ask(
        None,
        &Question {
            mood: Mood::Fine,
            title: "Remove KeyLight?",
            text: "This also deletes your KeyLight settings. Your laptop's own key for the light keeps working.",
            switches: &[],
            buttons: &["Remove", "Keep it"],
        },
    );
    reply.button == Some(0)
}

pub fn uninstall() {
    if !ask_to_remove() {
        return;
    }
    match try_uninstall() {
        Ok(()) => {
            let text = "Thanks for trying it.";
            dialog::tell(None, Mood::Fine, "KeyLight is gone", text);
        }
        Err(error) => show("KeyLight couldn't be removed completely", &error),
    }
}

fn try_uninstall() -> Result<()> {
    stop_the_running_one()?;
    startup::remove()?;
    for place in [&FOLDERID_Programs, &FOLDERID_Desktop] {
        remove_if_there(&shortcut_in(folder(place)?))?;
    }
    Settings::delete()?;
    // The program and its place in the list go last. If something above failed,
    // you can still try again from the list.
    remove_program(&installed_program()?)?;
    let result = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, APP_LIST) };
    if result != ERROR_FILE_NOT_FOUND {
        result.ok()?;
    }
    Ok(())
}

/// Shows what went wrong.
fn show(what: &str, error: &Error) {
    dialog::tell(None, Mood::Problem, what, &error.message());
}

/// Asks a running KeyLight to close, and waits until it has. Returns whether
/// there was one.
fn stop_the_running_one() -> Result<bool> {
    let Ok(window) = (unsafe { FindWindowW(ui::CLASS_NAME, None) }) else {
        return Ok(false);
    };
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, id)?;
        // Windows refuses this if the other one runs as administrator and we don't.
        let asked = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
        let closed = asked.is_ok() && WaitForSingleObject(process, 10_000) == WAIT_OBJECT_0;
        let _ = CloseHandle(process);
        if !closed {
            let text = "KeyLight is still running. Choose Exit in its tray menu and try again.";
            return Err(Error::new(E_FAIL, text));
        }
    }
    Ok(true)
}

/// Deletes the program and its folder.
fn remove_program(program: &Path) -> Result<()> {
    if remove_if_there(program).is_err() {
        // Usually the file is in use, because it is US: a program can't delete
        // itself while it runs. But it can be MOVED.
        move_away(program)?;
    }
    // Only there if installing was once interrupted.
    let _ = remove_if_there(&program.with_extension("new"));
    if let Some(folder) = program.parent() {
        // Only removes an empty folder. If you put something there, it stays.
        let _ = fs::remove_dir(folder);
    }
    Ok(())
}

/// Moves a program that is in use out of the way, and returns where it is now. We
/// can't delete it yet. Installing KeyLight again deletes it, and so can Windows
/// when it cleans up temporary files.
fn move_away(program: &Path) -> Result<PathBuf> {
    let name = format!("{REMOVED}{}.exe", std::process::id());
    let mut result = Err(Error::from(E_FAIL));
    for folder in places_for_leftovers(program) {
        let away = folder.join(&name);
        match fs::rename(program, &away) {
            Ok(()) => return Ok(away),
            Err(error) => result = Err(error.into()),
        }
    }
    result
}

/// The folder for temporary files is best, because Windows cleans it. But a program
/// that is in use can't move to another drive, and that folder may be on one. Then
/// we use the folder that KeyLight's own folder is in.
fn places_for_leftovers(program: &Path) -> Vec<PathBuf> {
    let next_to_ours = program.parent().and_then(Path::parent);
    // `chain` puts one more item after the first; `None` adds nothing.
    std::iter::once(std::env::temp_dir())
        .chain(next_to_ours.map(Path::to_path_buf))
        .collect()
}

/// Deletes what `move_away` left behind earlier. It doesn't matter if that fails.
fn clear_leftovers(program: &Path) {
    for folder in places_for_leftovers(program) {
        let Ok(files) = fs::read_dir(folder) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(REMOVED) && name.ends_with(".exe") {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

fn remove_if_there(file: &Path) -> std::io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn is_in_app_list() -> bool {
    let name = w!("DisplayName");
    let kind = RRF_RT_REG_SZ;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, APP_LIST, name, kind, None, None, None).is_ok() }
}

/// Adds KeyLight to Settings > Apps > Installed apps.
fn add_to_app_list(program: &Path) -> Result<()> {
    let path = program.display();
    let kilobytes = fs::metadata(program)?.len().div_ceil(1024) as u32;
    let set_text = |name: PCWSTR, text: &str| {
        // The registry wants UTF-16 with a zero at the end. Sizes are in bytes.
        let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let size = text.len() * size_of::<u16>();
        set_value(name, REG_SZ.0, text.as_ptr() as _, size)
    };
    let set_number = |name: PCWSTR, number: u32| {
        let pointer = &number as *const u32 as _;
        set_value(name, REG_DWORD.0, pointer, size_of::<u32>())
    };
    set_text(w!("DisplayName"), "KeyLight")?;
    // `env!` reads the version from Cargo.toml while compiling.
    set_text(w!("DisplayVersion"), env!("CARGO_PKG_VERSION"))?;
    set_text(w!("DisplayIcon"), &format!("{path}"))?;
    set_text(w!("UninstallString"), &format!("\"{path}\" --uninstall"))?;
    set_number(w!("EstimatedSize"), kilobytes)?;
    set_number(w!("NoModify"), 1)?; // no "Modify" button
    set_number(w!("NoRepair"), 1)
}

fn set_value(name: PCWSTR, kind: u32, value: *const c_void, size: usize) -> Result<()> {
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            APP_LIST,
            name,
            kind,
            Some(value),
            size as u32,
        )
        .ok()
    }
}

fn shortcut_in(folder: PathBuf) -> PathBuf {
    folder.join("KeyLight.lnk")
}

/// Makes a shortcut to the program. It shows the logo inside the program.
fn make_shortcut(program: &Path, folder: PathBuf) -> Result<()> {
    let program = HSTRING::from(program);
    let file = HSTRING::from(shortcut_in(folder).as_path());
    with_com(move || unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&program)?;
        link.SetDescription(w!("Lights your keyboard while you type"))?;
        // The same object can also save itself: `cast` asks for that interface.
        link.cast::<IPersistFile>()?.Save(&file, true)
    })
}

/// Runs `job` on a short-lived thread of its own that is ready to use COM.
///
/// While COM waits for an answer it may let other window messages through. On a
/// thread without windows there are none, so nothing can get mixed up.
fn with_com(job: impl FnOnce() -> Result<()> + Send + 'static) -> Result<()> {
    let helper = thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = job();
        CoUninitialize();
        result
    });
    // `join` waits for the thread and hands us its result.
    helper.join().unwrap_or_else(|_| Err(Error::from(E_FAIL)))
}

/// Asks Windows where one of its special folders is. It may not exist yet.
fn folder(which: &GUID) -> Result<PathBuf> {
    unsafe {
        let text = SHGetKnownFolderPath(which, KF_FLAG_DONT_VERIFY, None)?;
        let path = text.to_string();
        CoTaskMemFree(Some(text.0 as _)); // Windows lent us this memory
        Ok(PathBuf::from(path?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capitals_make_no_difference_in_a_path() {
        let a = Path::new(r"C:\Users\Anna\Programs\KeyLight\keylight.exe");
        let b = Path::new(r"c:\users\anna\programs\keylight\KeyLight.EXE");
        assert!(same_path(a, b));
        assert!(!same_path(a, Path::new(r"C:\Downloads\keylight.exe")));
    }

    #[test]
    fn the_program_belongs_in_your_own_folder() {
        let program = installed_program().unwrap();
        let yours = std::env::var_os("LOCALAPPDATA").unwrap();
        assert!(program.starts_with(yours));
        assert!(program.ends_with(r"KeyLight\keylight.exe"));
        assert!(!is_installed()); // the tests run from the project folder
    }

    /// Works in a temporary folder of its own, not on your desktop.
    #[test]
    fn a_shortcut_can_be_made_and_a_program_removed() {
        let place = std::env::temp_dir().join(format!("keylight-test-{}", std::process::id()));
        fs::create_dir_all(&place).unwrap();
        let program = place.join("keylight.exe");
        fs::write(&program, "not really a program").unwrap();
        fs::write(program.with_extension("new"), "left behind").unwrap();
        make_shortcut(&program, place.clone()).unwrap();
        let shortcut = shortcut_in(place.clone());
        assert!(shortcut.exists());
        remove_if_there(&shortcut).unwrap();
        remove_if_there(&shortcut).unwrap(); // a second time is fine too
        remove_program(&program).unwrap();
        assert!(!place.exists());
    }

    #[test]
    fn the_mark_of_the_web_is_not_copied() {
        let place = std::env::temp_dir().join(format!("keylight-mark-{}", std::process::id()));
        fs::create_dir_all(&place).unwrap();
        let (from, to) = (place.join("downloaded.exe"), place.join("keylight.new"));
        // The mark is a second, hidden part of the same file, with a name after a colon.
        let mark = |file: &Path| PathBuf::from(format!("{}:Zone.Identifier", file.display()));
        for file in [&from, &to] {
            fs::write(file, "old").unwrap();
            fs::write(mark(file), "[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
        }
        fs::write(&from, "not really a program").unwrap();
        assert!(fs::read(mark(&from)).is_ok());
        copy_contents(&from, &to).unwrap();
        assert_eq!(fs::read(&to).unwrap(), b"not really a program");
        assert!(fs::read(mark(&to)).is_err());
        fs::remove_dir_all(&place).unwrap();
    }

    #[test]
    fn a_program_that_is_moved_away_can_be_put_back_or_cleared() {
        let place = std::env::temp_dir().join(format!("keylight-away-{}", std::process::id()));
        let program = place.join("KeyLight").join("keylight.exe");
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(&program, "not really a program").unwrap();
        let away = move_away(&program).unwrap();
        assert!(away.exists() && !program.exists());
        fs::rename(&away, &program).unwrap();
        // The second place, for when the temporary files are on another drive.
        let second = places_for_leftovers(&program)[1].clone();
        assert_eq!(second, place);
        fs::remove_dir_all(&place).unwrap();
    }
}
