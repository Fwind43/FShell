mod cwd;
mod desktop;
mod exec;
mod forward;
mod hostkeys;
mod local;
mod macros;
mod moba;
mod monitor;
mod profiles;
mod rdp;
mod vnc;
mod serial;
mod session;
mod sftp;
mod ssh;
mod store;
mod telnet;
mod x11;
#[cfg(windows)]
mod xserver;

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use bytes::Bytes;
use parking_lot::Mutex;
use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, Request};
use tauri::{AppHandle, Manager, State};

use hostkeys::HostKeys;
use macros::{Macro, Macros};
use profiles::{Profile, Profiles};
use session::{Answer, Cmd, DataSink, Event, Session};
use ssh::SshOptions;

struct App {
    sessions: Mutex<HashMap<u32, Arc<Session>>>,
    hosts: Arc<HostKeys>,
    profiles: Arc<Profiles>,
    macros: Arc<Macros>,
    /// Dropping or using a sender cancels that transfer.
    transfers: Mutex<HashMap<u32, tokio::sync::oneshot::Sender<()>>>,
}

impl App {
    fn get(&self, id: u32) -> Option<Arc<Session>> {
        self.sessions.lock().get(&id).cloned()
    }

    /// Ends everything the previous page started. A reloaded page has no way
    /// to reach those sessions, so their shells would stay until FShell exits.
    fn reset(&self) {
        for (_, session) in self.sessions.lock().drain() {
            session.close();
        }
        self.transfers.lock().clear();
    }
}

fn data_sink(channel: Channel<InvokeResponseBody>) -> DataSink {
    Arc::new(move |bytes| {
        let _ = channel.send(InvokeResponseBody::Raw(bytes));
    })
}

fn register(app: &App, id: u32, events: Channel<Event>) -> (Arc<Session>, tokio::sync::mpsc::UnboundedReceiver<Cmd>) {
    let (session, cmds) = Session::new(Arc::new(move |event| {
        let _ = events.send(event);
    }));
    app.sessions.lock().insert(id, session.clone());
    (session, cmds)
}

/// Runs a session to completion, then reports how it ended.
fn supervise(
    app: AppHandle,
    id: u32,
    session: Arc<Session>,
    work: impl Future<Output = Result<Option<u32>>> + Send + 'static,
) {
    tauri::async_runtime::spawn(async move {
        let (message, code) = match work.await {
            Ok(code) => (String::new(), code),
            Err(e) => (format!("{e:#}"), None),
        };
        {
            // After a reload the same id may already belong to a new session.
            let state = app.state::<App>();
            let mut sessions = state.sessions.lock();
            if sessions.get(&id).is_some_and(|current| Arc::ptr_eq(current, &session)) {
                sessions.remove(&id);
            }
        }
        session.emit(Event::Exit { message, code });
    });
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn open_local(
    handle: AppHandle,
    app: State<'_, App>,
    id: u32,
    shell: Option<String>,
    cols: u16,
    rows: u16,
    data: Channel<InvokeResponseBody>,
    events: Channel<Event>,
) {
    let (session, cmds) = register(&app, id, events);
    let work = local::run(session.clone(), cmds, shell, cols, rows, data_sink(data));
    supervise(handle, id, session, work);
}

#[tauri::command]
fn open_serial(
    handle: AppHandle,
    app: State<'_, App>,
    id: u32,
    options: serial::SerialOptions,
    data: Channel<InvokeResponseBody>,
    events: Channel<Event>,
) {
    let (session, cmds) = register(&app, id, events);
    let work = serial::run(session.clone(), cmds, options, data_sink(data));
    supervise(handle, id, session, work);
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn open_telnet(
    handle: AppHandle,
    app: State<'_, App>,
    id: u32,
    options: telnet::TelnetOptions,
    cols: u16,
    rows: u16,
    data: Channel<InvokeResponseBody>,
    events: Channel<Event>,
) {
    let (session, cmds) = register(&app, id, events);
    let work = telnet::run(session.clone(), cmds, options, cols, rows, data_sink(data));
    supervise(handle, id, session, work);
}

#[tauri::command]
fn list_serial_ports() -> Result<Vec<String>, String> {
    serial::ports().map_err(|e| format!("{e:#}"))
}

/// Stores what the user chose to remember once the login has worked.
fn keep_secrets(
    store: Arc<Profiles>,
    origin: Option<String>,
    to: SshOptions,
    page: Arc<Session>,
) -> impl FnOnce(Vec<ssh::Learned>) + Send {
    move |learned| {
        tauri::async_runtime::spawn(async move {
            let work = move || store.remember(origin.as_deref(), &to, learned);
            page.emit(match blocking(work).await {
                Ok(profile) => Event::Remembered { profile },
                Err(message) => Event::NotRemembered { message },
            });
        });
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn open_ssh(
    handle: AppHandle,
    app: State<'_, App>,
    id: u32,
    mut options: SshOptions,
    profile: Option<String>,
    cols: u16,
    rows: u16,
    data: Channel<InvokeResponseBody>,
    events: Channel<Event>,
) {
    let (session, cmds) = register(&app, id, events);
    let hosts = app.hosts.clone();
    let profiles = app.profiles.clone();
    let shell = session.clone();
    let work = async move {
        let (store, origin) = (profiles.clone(), profile.clone());
        if let Some(profile) = profile {
            options.forwards = profiles.forwards(&profile);
            let to = options.clone();
            // A locked credential store must not block the login: the user is asked instead.
            let read = move || {
                Ok((
                    profiles.password(&profile, &to)?,
                    profiles.passphrase(&profile, &to)?,
                    profiles.jump_secrets(&profile, &to)?,
                ))
            };
            match blocking(read).await {
                Ok((password, passphrase, jump_secrets)) => {
                    options.jump_secrets = jump_secrets;
                    options.password = password;
                    options.passphrase = passphrase;
                }
                Err(e) => eprintln!("{e}"),
            }
        }
        let remember = keep_secrets(store, origin, options.clone(), shell.clone());
        let out = data_sink(data);
        ssh::run(shell, cmds, hosts, options, cols, rows, out, remember).await
    };
    supervise(handle, id, session, work);
}

/// `cols` and `rows` are the size of the picture in pixels.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn open_desktop(
    handle: AppHandle,
    app: State<'_, App>,
    id: u32,
    mut options: desktop::DesktopOptions,
    profile: Option<String>,
    cols: u16,
    rows: u16,
    data: Channel<InvokeResponseBody>,
    events: Channel<Event>,
) {
    let (session, cmds) = register(&app, id, events);
    let hosts = app.hosts.clone();
    let profiles = app.profiles.clone();
    let shell = session.clone();
    let work = async move {
        let (store, origin) = (profiles.clone(), profile.clone());
        let place = options.place();
        if let Some(profile) = profile {
            let to = place.clone();
            // A locked credential store must not block the login: the user is asked instead.
            let read = move || {
                Ok((
                    profiles.password(&profile, &to)?,
                    profiles.jump_secrets(&profile, &to)?,
                ))
            };
            match blocking(read).await {
                Ok((password, jump_secrets)) => {
                    options.password = password;
                    options.jump_secrets = jump_secrets;
                }
                Err(e) => eprintln!("{e}"),
            }
        }
        let remember = keep_secrets(store, origin, place, shell.clone());
        let out = data_sink(data);
        // On a thread of its own: decoding is heavy, and the login of IronRDP is not provably `Send`.
        let run = move || {
            tauri::async_runtime::block_on(async move {
                if options.vnc {
                    vnc::run(shell, cmds, hosts, options, cols, rows, out, remember).await
                } else {
                    rdp::run(shell, cmds, hosts, options, cols, rows, out, remember).await
                }
            })
        };
        blocking(run).await.map_err(anyhow::Error::msg)
    };
    supervise(handle, id, session, work);
}

/// Input arrives as a raw body with the session id in a header, avoiding JSON.
#[tauri::command]
fn write(app: State<'_, App>, request: Request<'_>) -> Result<(), String> {
    let id = request
        .headers()
        .get("id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .ok_or("missing session id")?;
    let InvokeBody::Raw(body) = request.body() else {
        return Err("expected a binary body".into());
    };
    if let Some(session) = app.get(id) {
        session.send(Cmd::Input(Bytes::copy_from_slice(body)));
    }
    Ok(())
}

#[tauri::command]
fn resize(app: State<'_, App>, id: u32, cols: u16, rows: u16) {
    if let Some(session) = app.get(id) {
        session.send(Cmd::Resize { cols, rows });
    }
}

#[tauri::command]
fn ack(app: State<'_, App>, id: u32, bytes: usize) {
    if let Some(session) = app.get(id) {
        session.flow.ack(bytes);
    }
}

#[tauri::command]
fn respond(app: State<'_, App>, id: u32, answer: Option<Vec<String>>, remember: bool) {
    if let Some(session) = app.get(id) {
        session.respond(answer.map(|values| Answer { values, remember }));
    }
}

#[tauri::command]
fn close(app: State<'_, App>, id: u32) {
    if let Some(session) = app.get(id) {
        session.close();
    }
}

#[tauri::command]
fn forget_host(app: State<'_, App>, host: String, port: u16) -> Result<(), String> {
    app.hosts.forget(&host, port).map_err(|e| format!("{e:#}"))
}

/// Credential stores may wait for the user to unlock them, so keep them off async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn list_profiles(app: State<'_, App>) -> Vec<Profile> {
    app.profiles.list()
}

#[tauri::command]
async fn save_profile(
    app: State<'_, App>,
    profile: Profile,
    password: Option<String>,
) -> Result<(), String> {
    let profiles = app.profiles.clone();
    blocking(move || profiles.save(profile, password)).await
}

/// Adds the sessions of a MobaXterm export. `prefix` makes their ids unique.
#[tauri::command]
async fn import_sessions(
    app: State<'_, App>,
    handle: AppHandle,
    text: String,
    prefix: String,
) -> Result<moba::Report, String> {
    let profiles = app.profiles.clone();
    blocking(move || {
        let home = handle.path().home_dir()?;
        let (found, mut report) = moba::parse(&text, &prefix, &home.to_string_lossy());
        let total = found.len();
        report.added = profiles.import(found)?;
        report.existing = total - report.added;
        Ok(report)
    })
    .await
}

#[tauri::command]
async fn delete_profile(app: State<'_, App>, id: String) -> Result<(), String> {
    let profiles = app.profiles.clone();
    blocking(move || profiles.delete(&id)).await
}

#[tauri::command]
fn list_macros(app: State<'_, App>) -> Vec<Macro> {
    app.macros.list()
}

#[tauri::command]
async fn save_macro(app: State<'_, App>, new: Macro) -> Result<(), String> {
    let macros = app.macros.clone();
    blocking(move || macros.save(new)).await
}

#[tauri::command]
async fn delete_macro(app: State<'_, App>, id: String) -> Result<(), String> {
    let macros = app.macros.clone();
    blocking(move || macros.delete(&id)).await
}

fn text(e: impl Into<anyhow::Error>) -> String {
    format!("{:#}", e.into())
}

async fn files(app: &App, id: u32) -> Result<Arc<russh_sftp::client::SftpSession>, String> {
    let session = app.get(id).ok_or("The session is closed.")?;
    sftp::open(&session).await.map_err(text)
}

#[tauri::command]
async fn list_files(app: State<'_, App>, id: u32, path: String) -> Result<sftp::Listing, String> {
    sftp::list(&files(&app, id).await?, &path).await.map_err(text)
}

/// The folder the shell is in, or nothing while another program runs in it.
#[tauri::command]
async fn shell_dir(app: State<'_, App>, id: u32) -> Result<Option<String>, String> {
    let session = app.get(id).ok_or("The session is closed.")?;
    cwd::find(&session).await.map_err(text)
}

/// How busy the server is, or nothing if it cannot tell.
#[tauri::command]
async fn server_load(app: State<'_, App>, id: u32) -> Result<Option<monitor::Load>, String> {
    let session = app.get(id).ok_or("The session is closed.")?;
    monitor::read(&session).await.map_err(text)
}

#[tauri::command]
async fn add_forward(
    app: State<'_, App>,
    id: u32,
    forward: forward::Forward,
) -> Result<forward::Listed, String> {
    let session = app.get(id).ok_or("The session is closed.")?;
    forward::add(&session, forward).await.map_err(text)
}

#[tauri::command]
async fn remove_forward(app: State<'_, App>, id: u32, forward: u32) -> Result<(), String> {
    let session = app.get(id).ok_or("The session is closed.")?;
    forward::remove(&session, forward).await.map_err(text)
}

/// Makes the forwards open right now the ones this saved session starts with.
#[tauri::command]
async fn save_forwards(app: State<'_, App>, id: u32, profile: String) -> Result<(), String> {
    let session = app.get(id).ok_or("The session is closed.")?;
    let open = session.forwards.lock().specs();
    let profiles = app.profiles.clone();
    blocking(move || profiles.set_forwards(&profile, open)).await
}

#[tauri::command]
fn list_forwards(app: State<'_, App>, id: u32) -> Vec<forward::Listed> {
    app.get(id).map_or_else(Vec::new, |s| s.forwards.lock().list())
}

#[tauri::command]
async fn read_text(app: State<'_, App>, id: u32, path: String) -> Result<String, String> {
    sftp::read_text(&*files(&app, id).await?, &path).await.map_err(text)
}

#[tauri::command]
async fn write_text(
    app: State<'_, App>,
    id: u32,
    path: String,
    before: Option<String>,
    content: String,
) -> Result<(), String> {
    let sftp = files(&app, id).await?;
    sftp::write_text(&sftp, &path, before.as_deref(), &content)
        .await
        .map_err(text)
}

#[tauri::command]
async fn make_dir(app: State<'_, App>, id: u32, path: String) -> Result<(), String> {
    files(&app, id).await?.create_dir(path).await.map_err(text)
}

#[tauri::command]
async fn rename_file(app: State<'_, App>, id: u32, from: String, to: String) -> Result<(), String> {
    sftp::rename(&*files(&app, id).await?, &from, &to).await.map_err(text)
}

#[tauri::command]
async fn remove_file(app: State<'_, App>, id: u32, path: String) -> Result<(), String> {
    sftp::remove(&*files(&app, id).await?, &path).await.map_err(text)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn transfer(
    app: State<'_, App>,
    id: u32,
    transfer: u32,
    upload: bool,
    local: PathBuf,
    remote: String,
    overwrite: bool,
    progress: Channel<(u64, u64)>,
) -> Result<Vec<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.transfers.lock().insert(transfer, tx);
    let cancel = async {
        let _ = rx.await;
    };
    let report = |done, total| {
        let _ = progress.send((done, total));
    };
    let work = async {
        let sftp = files(&app, id).await?;
        // The caller names a path. Whether it is a folder is decided here.
        let folder = if upload {
            tokio::fs::metadata(&local).await.map_err(text)?.is_dir()
        } else {
            sftp.metadata(remote.as_str()).await.map_err(text)?.is_dir()
        };
        match (upload, folder) {
            (true, true) => sftp::upload_dir(&sftp, &local, &remote, overwrite, cancel, report).await,
            (false, true) => sftp::download_dir(&sftp, &remote, &local, overwrite, cancel, report).await,
            (true, false) => sftp::upload(&sftp, &local, &remote, overwrite, cancel, report).await.map(|()| Vec::new()),
            (false, false) => sftp::download(&sftp, &remote, &local, overwrite, cancel, report).await.map(|()| Vec::new()),
        }
        .map_err(text)
    };
    let result = work.await;
    app.transfers.lock().remove(&transfer);
    result
}

#[tauri::command]
fn cancel_transfer(app: State<'_, App>, transfer: u32) {
    app.transfers.lock().remove(&transfer);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .on_page_load(|webview, payload| {
            if let tauri::webview::PageLoadEvent::Started = payload.event() {
                if let Some(app) = webview.try_state::<App>() {
                    app.reset();
                }
            }
        })
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            app.manage(App {
                sessions: Mutex::default(),
                hosts: Arc::new(HostKeys::load(dir.join("known_hosts.json"))?),
                profiles: Arc::new(Profiles::load(dir.join("sessions.json"))?),
                macros: Arc::new(Macros::load(dir.join("macros.json"))?),
                transfers: Mutex::default(),
            });
            // Built here because the configuration cannot allow reading the clipboard,
            // and pasting with the right button would ask for permission.
            let window = app.config().app.windows[0].clone();
            tauri::WebviewWindowBuilder::from_config(app.handle(), &window)?
                .enable_clipboard_access()
                .build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            open_local,
            add_forward,
            remove_forward,
            list_forwards,
            save_forwards,
            open_ssh,
            open_serial,
            open_telnet,
            open_desktop,
            list_serial_ports,
            write,
            resize,
            ack,
            respond,
            close,
            forget_host,
            list_profiles,
            save_profile,
            import_sessions,
            delete_profile,
            list_macros,
            save_macro,
            delete_macro,
            list_files,
            shell_dir,
            server_load,
            read_text,
            write_text,
            make_dir,
            rename_file,
            remove_file,
            transfer,
            cancel_transfer
        ])
        .build(tauri::generate_context!())
        .expect("failed to start FShell")
        .run(|handle, event| {
            if let tauri::RunEvent::Exit = event {
                for session in handle.state::<App>().sessions.lock().values() {
                    session.close();
                }
                local::wait_closed(Duration::from_secs(2));
                #[cfg(windows)]
                xserver::stop();
            }
        });
}
