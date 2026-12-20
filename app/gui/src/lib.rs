#[allow(dead_code)]
mod msg {
    include!(concat!(env!("OUT_DIR"), "/messages.rs"));
}

use std::{future::Future, path::PathBuf, pin::Pin};

use anyhow::Result;
use lightdown_app::{Download, Row, Selection, native::Native};
use slint::{ComponentHandle, ModelRc, SharedString};
use tokio::sync::mpsc;

#[cfg(target_os = "android")]
mod android;
slint::include_modules!();

struct Platform {
    home: PathBuf,
    #[cfg(target_os = "android")]
    app: slint::android::AndroidApp,
}

#[cfg(not(target_os = "android"))]
pub fn desktop() -> Result<()> {
    let home = lightdown_app::native::documents_home().or_else(|| {
        rfd::FileDialog::new()
            .set_title(msg::PICK_HOME)
            .pick_folder()
            .map(|p| p.join("Lightdown"))
    });
    if let Some(home) = home {
        run(Platform { home })?;
    }
    Ok(())
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    let Some(home) = app.internal_data_path() else {
        return;
    };
    if slint::android::init(app.clone()).is_ok() {
        let _ = run(Platform { home, app });
    }
}

enum Action {
    Publish(bool),
    Stop,
    Browse(String),
    Select(u32, bool),
    Download,
    Cancel,
    Quit,
}

#[derive(Clone)]
struct Ui(slint::Weak<MainWindow>);

impl Ui {
    fn update(&self, f: impl FnOnce(MainWindow) + Send + 'static) {
        let _ = self.0.upgrade_in_event_loop(f);
    }

    fn notice(&self, message: impl Into<String>) {
        let msg = message.into();
        self.update(move |ui| ui.set_notice(msg.into()));
    }

    fn shared(&self, names: Vec<String>) {
        self.update(move |ui| {
            ui.set_preparing(false);
            ui.set_sharing(true);
            ui.set_shared(ModelRc::from(
                names
                    .into_iter()
                    .map(SharedString::from)
                    .collect::<Vec<_>>()
                    .as_slice(),
            ));
        });
    }

    fn selection(&self, selection: Option<&Selection>) {
        let rows = selection.map(Selection::rows).unwrap_or_default();
        let count = selection.map_or(0, Selection::count);
        self.update(move |ui| {
            ui.set_selected(count as i32);
            let rows = rows
                .into_iter()
                .map(
                    |Row {
                         id,
                         label,
                         depth,
                         checked,
                         partial,
                         folder,
                     }| FileRow {
                        index: id as i32,
                        label: label.into(),
                        depth: depth as i32,
                        checked,
                        partial,
                        folder,
                    },
                )
                .collect::<Vec<_>>();
            ui.set_entries(ModelRc::from(rows.as_slice()));
        });
    }
}

fn run(platform: Platform) -> Result<()> {
    let window = MainWindow::new()?;
    window.set_mobile(cfg!(target_os = "android"));
    window.set_location(platform.home.to_string_lossy().as_ref().into());
    let (tx, rx) = mpsc::unbounded_channel();
    let send = |action: fn() -> Action| {
        let tx = tx.clone();
        move || {
            let _ = tx.send(action());
        }
    };
    let publish = tx.clone();
    window.on_publish(move |folder| {
        let _ = publish.send(Action::Publish(folder));
    });
    let browse = tx.clone();
    window.on_list(move |peer| {
        let _ = browse.send(Action::Browse(peer.to_string()));
    });
    let select = tx.clone();
    window.on_select_file(move |id, checked| {
        let _ = select.send(Action::Select(id as u32, checked));
    });
    window.on_stop(send(|| Action::Stop));
    window.on_download(send(|| Action::Download));
    window.on_cancel(send(|| Action::Cancel));

    let ui = Ui(window.as_weak());
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new()?;
        let result = runtime.block_on(async {
            let native = Native::open(platform.home.clone()).await?;
            ui.update({
                let id = native.session.id().to_string();
                move |w| w.set_own_id(id.into())
            });
            ui.notice("");
            controller(&native, &platform, &ui, rx).await;
            native.close().await
        });
        if let Err(e) = &result {
            ui.notice(format!("{e:#}"));
        }
        runtime.shutdown_timeout(std::time::Duration::from_secs(2));
        result
    });
    #[cfg(not(target_os = "android"))]
    let _ = tx.send(Action::Publish(false));
    let result = window.run();
    let _ = tx.send(Action::Quit);
    thread
        .join()
        .map_err(|_| anyhow::anyhow!("Network thread stopped"))??;
    result?;
    Ok(())
}

// Own each future in the controller. Replacing it cancels its network work,
// drops private temporary files and prevents stale results updating the view.
type Job<'a, T> = Option<Pin<Box<dyn Future<Output = Result<T>> + 'a>>>;
async fn wait<T>(job: &mut Job<'_, T>) -> Result<T> {
    match job {
        Some(task) => task.await,
        None => std::future::pending().await,
    }
}

async fn controller(
    native: &Native,
    platform: &Platform,
    ui: &Ui,
    mut actions: mpsc::UnboundedReceiver<Action>,
) {
    let mut publishing: Job<'_, ()> = None;
    let mut browsing: Job<'_, Selection> = None;
    let mut saving: Job<'_, ()> = None;
    let mut selection: Option<Selection> = None;
    enum Event {
        Action(Action),
        Listed(Result<Selection>),
        Published(Result<()>),
        Saved(Result<()>),
    }
    loop {
        let event = tokio::select! {
            action = actions.recv() => Event::Action(action.unwrap_or(Action::Quit)),
            result = wait(&mut browsing) => Event::Listed(result),
            result = wait(&mut publishing) => Event::Published(result),
            result = wait(&mut saving) => Event::Saved(result),
        };
        match event {
            Event::Action(Action::Quit) => break,
            Event::Action(Action::Publish(folder)) if publishing.is_none() => {
                ui.update(|w| {
                    w.set_preparing(true);
                    w.set_notice("".into());
                });
                publishing = Some(Box::pin(publish(native, platform, ui, folder)));
            }
            Event::Action(Action::Stop) => {
                publishing = None;
                stop(native, ui);
            }
            Event::Action(Action::Browse(id)) if saving.is_none() => {
                selection = None;
                ui.selection(None);
                let busy = !id.is_empty();
                ui.update(move |w| {
                    w.set_browsing(busy);
                    w.set_notice("".into());
                });
                browsing = if busy {
                    Some(Box::pin(async move { native.session.browse(&id).await }))
                } else {
                    None
                };
            }
            Event::Action(Action::Select(id, checked)) if saving.is_none() => {
                if let Some(current) = &mut selection {
                    current.select(id, checked);
                    ui.selection(Some(current));
                }
            }
            Event::Action(Action::Download) if saving.is_none() => {
                if let Some(current) = &selection {
                    match current.prepare_download() {
                        Ok(plan) => {
                            ui.update(|w| w.set_downloading(true));
                            saving = Some(Box::pin(save(native, platform, ui, plan)));
                        }
                        Err(e) => ui.notice(e.to_string()),
                    }
                }
            }
            Event::Action(Action::Cancel) => {
                saving = None;
                ui.update(|w| w.set_downloading(false));
                ui.notice(msg::SAVE_CANCELLED);
            }
            Event::Action(_) => {}
            Event::Listed(result) => {
                browsing = None;
                ui.update(|w| w.set_browsing(false));
                match result {
                    Ok(current) => {
                        if current.rows().len() == 1 {
                            ui.notice(msg::EMPTY_LIST);
                        }
                        ui.selection(Some(&current));
                        selection = Some(current);
                    }
                    Err(e) => ui.notice(format!("{e:#}")),
                }
            }
            Event::Published(result) => {
                publishing = None;
                stop(native, ui);
                if let Err(e) = result {
                    ui.notice(format!("{e:#}"));
                }
            }
            Event::Saved(result) => {
                saving = None;
                ui.update(|w| w.set_downloading(false));
                match result {
                    Ok(()) => ui.notice(msg::SAVE_COMPLETE),
                    Err(e) => ui.notice(format!("{e:#}")),
                }
            }
        }
    }
}

fn stop(native: &Native, ui: &Ui) {
    native.session.stop_sharing();
    ui.update(|w| {
        w.set_sharing(false);
        w.set_preparing(false);
        w.set_shared(ModelRc::default());
    });
}

#[cfg(not(target_os = "android"))]
async fn publish(native: &Native, _platform: &Platform, ui: &Ui, _folder: bool) -> Result<()> {
    native
        .watch(|entries| ui.shared(entries.into_iter().map(|entry| entry.name).collect()))
        .await
}

#[cfg(target_os = "android")]
async fn publish(native: &Native, platform: &Platform, ui: &Ui, folder: bool) -> Result<()> {
    let staging = tempfile::tempdir_in(&platform.home)?;
    let files = android::pick(&platform.app, staging.path(), folder).await?;
    if files.is_empty() {
        return Ok(());
    }
    native.import(files).await?;
    drop(staging);
    ui.shared(
        native
            .session
            .shares
            .entries()
            .into_iter()
            .map(|entry| entry.name)
            .collect(),
    );
    std::future::pending().await
}

async fn save(native: &Native, platform: &Platform, ui: &Ui, plan: Download) -> Result<()> {
    #[cfg(target_os = "android")]
    let staging = tempfile::tempdir_in(&platform.home)?;
    #[cfg(target_os = "android")]
    let dir = staging.path().to_owned();
    #[cfg(not(target_os = "android"))]
    let dir = platform.home.join("download");
    let total = plan.files.len();
    ui.notice(format!("0 / {total}"));
    native
        .download(&plan, &dir, |i| ui.notice(format!("{i} / {total}")))
        .await?;
    #[cfg(target_os = "android")]
    android::save(&platform.app, &dir, &plan).await?;
    Ok(())
}
