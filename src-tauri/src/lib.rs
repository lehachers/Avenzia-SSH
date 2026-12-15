use avenzia_ssh_core::{self as ssh, Credentials, Error, Profile};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Serialize;
use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{ipc::Channel, Manager, State};

const MAX_INPUT_BYTES: usize = 32768;

#[derive(Clone)]
struct Workspace {
    directory: PathBuf,
    portable: bool,
    files: Arc<Mutex<()>>,
    sessions: Arc<Mutex<HashMap<String, SessionHandle>>>,
}

impl Workspace {
    fn new(app: &tauri::AppHandle) -> tauri::Result<Self> {
        #[cfg(target_os = "windows")]
        if let Some(directory) = portable_directory() {
            return Ok(Self::at(directory, true));
        }
        Ok(Self::at(app.path().app_local_data_dir()?, false))
    }

    fn at(directory: PathBuf, portable: bool) -> Self {
        Self {
            directory,
            portable,
            files: Default::default(),
            sessions: Default::default(),
        }
    }

    fn remove(&self, id: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(session) = sessions.remove(id) {
                session.closed.store(true, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn portable_directory() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let directory = executable.parent()?;
    directory
        .join("portable.flag")
        .is_file()
        .then(|| directory.join("data"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    profiles: Vec<Profile>,
    portable: bool,
    updater: bool,
    version: String,
}

#[cfg(target_os = "windows")]
#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
enum StartupProbe<'a> {
    Ready { portable: bool, updater: bool },
    Failed { message: &'a str },
}

#[cfg(target_os = "windows")]
fn startup_probe_path() -> Option<PathBuf> {
    std::env::args_os()
        .any(|argument| argument == "--verify-startup")
        .then(|| std::env::temp_dir().join(format!("avenzia-startup-{}.json", std::process::id())))
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Event {
    Output { data: String },
    Closed { message: String },
}

struct SessionHandle {
    sender: SyncSender<Message>,
    closed: Arc<AtomicBool>,
}

enum Message {
    Input(Vec<u8>),
    Resize(u32, u32),
}

#[tauri::command]
fn settings(app: tauri::AppHandle, workspace: State<'_, Workspace>) -> Result<Settings, Error> {
    let _guard = workspace.files.lock().map_err(Error::operation)?;
    let settings = Settings {
        profiles: ssh::load_json(&workspace.directory.join("profiles.json"))?,
        portable: workspace.portable,
        updater: cfg!(target_os = "windows")
            && !workspace.portable
            && app.config().plugins.0.contains_key("updater"),
        version: app.package_info().version.to_string(),
    };

    #[cfg(target_os = "windows")]
    if let Some(path) = startup_probe_path() {
        ssh::save_json(
            &path,
            &StartupProbe::Ready {
                portable: settings.portable,
                updater: settings.updater,
            },
        )?;
    }

    Ok(settings)
}

#[tauri::command]
fn save_profiles(workspace: State<'_, Workspace>, profiles: Vec<Profile>) -> Result<(), Error> {
    for profile in &profiles {
        profile.validate()?;
    }
    let _guard = workspace.files.lock().map_err(Error::operation)?;
    ssh::save_json(&workspace.directory.join("profiles.json"), &profiles)
}

#[tauri::command]
async fn open_session(
    workspace: State<'_, Workspace>,
    id: String,
    profile: Profile,
    credentials: Credentials,
    fingerprint: Option<String>,
    columns: u32,
    rows: u32,
    events: Channel<Event>,
) -> Result<(), Error> {
    let workspace = workspace.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let session = ssh::connect(&profile, &credentials, |profile, observed| {
            let _guard = workspace.files.lock().map_err(Error::operation)?;
            ssh::verify_host(
                &workspace.directory.join("hosts.json"),
                profile,
                observed,
                fingerprint.as_deref(),
            )
        })?;
        drop(credentials);
        let mut channel = session.channel_session().map_err(Error::operation)?;
        channel
            .request_pty(
                "xterm-256color",
                None,
                Some((columns.clamp(2, 1000), rows.clamp(1, 1000), 0, 0)),
            )
            .map_err(Error::operation)?;
        channel
            .handle_extended_data(ssh2::ExtendedData::Merge)
            .map_err(Error::operation)?;
        channel.shell().map_err(Error::operation)?;
        session.set_blocking(false);
        session.set_keepalive(true, 20);

        let (sender, receiver) = mpsc::sync_channel(128);
        let closed = Arc::new(AtomicBool::new(false));
        {
            let mut sessions = workspace.sessions.lock().map_err(Error::operation)?;
            match sessions.entry(id.clone()) {
                std::collections::hash_map::Entry::Vacant(slot) => slot.insert(SessionHandle {
                    sender,
                    closed: closed.clone(),
                }),
                std::collections::hash_map::Entry::Occupied(_) => {
                    return Err(Error::operation("Cette session existe déjà."));
                }
            };
        }
        let worker_workspace = workspace.clone();
        let worker_id = id.clone();
        if let Err(error) = thread::Builder::new()
            .name("avenzia-ssh".into())
            .spawn(move || {
                let result = pump(&session, &mut channel, receiver, &events, &closed);
                worker_workspace.remove(&worker_id);
                let message = result.err().unwrap_or_else(|| "Session terminée.".into());
                let _ = events.send(Event::Closed { message });
            })
        {
            workspace.remove(&id);
            return Err(Error::operation(error));
        }
        Ok(())
    })
    .await
    .map_err(Error::operation)?
}

fn pump(
    session: &ssh2::Session,
    channel: &mut ssh2::Channel,
    receiver: Receiver<Message>,
    events: &Channel<Event>,
    closed: &AtomicBool,
) -> Result<(), String> {
    let mut buffer = [0; 16 * 1024];
    let mut input: Option<(Vec<u8>, usize)> = None;
    let mut resize = None;
    let mut keepalive_at = Instant::now() + Duration::from_secs(20);
    while !closed.load(Ordering::Relaxed) {
        if input.is_none() {
            match receiver.try_recv() {
                Ok(Message::Input(bytes)) => input = Some((bytes, 0)),
                Ok(Message::Resize(columns, rows)) => resize = Some((columns, rows)),
                Err(TryRecvError::Disconnected) => return Ok(()),
                Err(TryRecvError::Empty) => (),
            }
        }
        let mut active = false;
        match channel.read(&mut buffer) {
            Ok(0) if channel.eof() => return Ok(()),
            Ok(0) => (),
            Ok(count) => {
                events
                    .send(Event::Output {
                        data: STANDARD.encode(&buffer[..count]),
                    })
                    .map_err(|error| error.to_string())?;
                active = true;
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => (),
            Err(error) => return Err(error.to_string()),
        }
        if let Some((bytes, offset)) = &mut input {
            match channel.write(&bytes[*offset..]) {
                Ok(count) => {
                    active |= count > 0;
                    *offset += count;
                    if *offset == bytes.len() {
                        input = None;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => (),
                Err(error) => return Err(error.to_string()),
            }
        }
        if let Some((columns, rows)) = resize {
            match channel.request_pty_size(columns, rows, None, None) {
                Ok(()) => resize = None,
                Err(error) if error.code() == ssh2::ErrorCode::Session(-37) => (),
                Err(error) => return Err(error.to_string()),
            }
        }
        if Instant::now() >= keepalive_at && input.is_none() && resize.is_none() {
            match session.keepalive_send() {
                Ok(seconds) => {
                    keepalive_at = Instant::now() + Duration::from_secs(u64::from(seconds.max(1)));
                }
                Err(error) if error.code() == ssh2::ErrorCode::Session(-37) => (),
                Err(error) => return Err(error.to_string()),
            }
        }
        if !active {
            thread::sleep(Duration::from_millis(12));
        }
    }
    Ok(())
}

fn send(workspace: &Workspace, id: &str, message: Message) -> Result<(), Error> {
    let sessions = workspace.sessions.lock().map_err(Error::operation)?;
    sessions
        .get(id)
        .ok_or_else(|| Error::operation("La session est fermée."))?
        .sender
        .try_send(message)
        .map_err(Error::operation)
}

#[tauri::command]
fn terminal_input(workspace: State<'_, Workspace>, id: String, data: String) -> Result<(), Error> {
    if data.is_empty() || data.len() > MAX_INPUT_BYTES {
        return Err(Error::operation("Taille de saisie incorrecte."));
    }
    send(&workspace, &id, Message::Input(data.into_bytes()))
}

#[tauri::command]
fn terminal_resize(
    workspace: State<'_, Workspace>,
    id: String,
    columns: u32,
    rows: u32,
) -> Result<(), Error> {
    send(
        &workspace,
        &id,
        Message::Resize(columns.clamp(2, 1000), rows.clamp(1, 1000)),
    )
}

#[tauri::command]
fn close_session(workspace: State<'_, Workspace>, id: String) {
    workspace.remove(&id);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    let builder = tauri::Builder::default();
    #[cfg(target_os = "windows")]
    let builder =
        if portable_directory().is_none() && context.config().plugins.0.contains_key("updater") {
            builder.plugin(tauri_plugin_updater::Builder::new().build())
        } else {
            builder
        };

    let result = builder
        .setup(|app| {
            let workspace = Workspace::new(app.handle())?;
            app.manage(workspace);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            settings,
            save_profiles,
            open_session,
            terminal_input,
            terminal_resize,
            close_session,
        ])
        .run(context);

    if let Err(error) = result {
        report_startup_error(&error);
    }
}

#[cfg(target_os = "windows")]
fn report_startup_error(error: &tauri::Error) -> ! {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    let message = format!("Avenzia SSH n’a pas pu démarrer.\n\n{error}");
    eprintln!("{message}");
    if let Some(path) = startup_probe_path() {
        let _ = ssh::save_json(&path, &StartupProbe::Failed { message: &message });
        std::process::exit(1);
    }

    let title: Vec<u16> = "Avenzia SSH".encode_utf16().chain([0]).collect();
    let message: Vec<u16> = message.encode_utf16().chain([0]).collect();
    // Both strings are null-terminated and remain alive for the duration of the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
    std::process::exit(1);
}

#[cfg(not(target_os = "windows"))]
fn report_startup_error(error: &tauri::Error) -> ! {
    panic!("Avenzia SSH n’a pas pu démarrer. {error}");
}
